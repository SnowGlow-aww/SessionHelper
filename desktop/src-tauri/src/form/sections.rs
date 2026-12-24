//! 清单的内容：各节、各组与各项的次序、范围和说明。手机的一份与原版相同；桌面的一份说明较详，另有文件夹、手机访问、通用页与专用部件的位置。

use super::{swatch, Audience};
use crate::context::App;
use crate::contract::*;
use crate::settings::{self, Preset, TODAY_LIMIT};
use crate::usage::model::app_name;
use crate::{i18n, icons, sources, t, tc, themes};
use serde_json::Value;

/// 统计用量的全部工具，次序与原版的 `UsageApp` 相同
const USAGE_APPS: [&str; 18] = ["claude", "claude-desktop", "codex", "gemini", "grokbuild", "opencode", "pi", "mcode", "kimi", "dsh", "ftai", "agy", "omp", "copilot", "workbuddy", "codebuddy", "zcode", "qoder"];

/// 在列出的一项上补充说明、是否可改
trait Details: Sized {
    fn note(self, text: String) -> Self;
    /// 说明直接显示，不收进问号；只有桌面区分
    fn pinned(self, text: String) -> Self;
    fn when(self, enabled: bool) -> Self;
    fn zero(self, text: String) -> Self;
}

impl Details for FormItem {
    fn note(mut self, text: String) -> Self {
        self.note = Some(text);
        self
    }
    fn pinned(mut self, text: String) -> Self {
        (self.note, self.pinned) = (Some(text), true);
        self
    }
    fn when(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// 取零时的含义，例如“不限”
    fn zero(mut self, text: String) -> Self {
        if let FormKind::Number { zero, .. } = &mut self.kind {
            *zero = Some(text);
        }
        self
    }
}

fn item(path: &str, title: String, value: impl Into<FormValue>, kind: FormKind) -> FormItem {
    FormItem { path: path.into(), title, value: value.into(), enabled: true, note: None, pinned: false, kind }
}

impl From<Value> for FormValue {
    fn from(value: Value) -> Self {
        serde_json::from_value(value).unwrap_or(FormValue::Empty(()))
    }
}

impl From<&str> for FormValue {
    fn from(value: &str) -> Self {
        FormValue::Text(value.into())
    }
}

fn slot(slot: FormSlot) -> FormItem {
    item("", String::new(), Value::Null, FormKind::Slot { slot })
}

fn option(value: &str, title: String) -> Choice {
    Choice { value: value.into(), title }
}

fn group(title: impl Into<Option<String>>, items: Vec<FormItem>) -> FormGroup {
    FormGroup { title: title.into(), note: None, items }
}

impl FormGroup {
    fn note(mut self, text: String) -> Self {
        self.note = Some(text);
        self
    }
}

/// 设置中的取值以其在 JSON 中的写法为值
fn name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(String::from)).unwrap_or_default()
}

fn choices<T: serde::Serialize>(all: &[T], title: impl Fn(&T) -> String) -> Vec<Choice> {
    all.iter().map(|value| option(&name(value), title(value))).collect()
}

/// 数量为一时的单位：英文去掉词尾的 s
fn unit_label(unit: String, value: &FormValue) -> String {
    match unit.strip_suffix('s') {
        Some(single) if i18n::current() == Language::English && *value == FormValue::Whole(1) && unit.len() > 3 => single.into(),
        _ => unit,
    }
}

/// 接连的两句：英文之间空一格
fn sentences(parts: [String; 2]) -> String {
    parts.join(if i18n::current() == Language::English { " " } else { "" })
}

fn response_title(value: &Response) -> String {
    match value {
        Response::Ignore => t!("不处理"),
        Response::Notify => t!("仅提醒"),
        Response::Pause => t!("提醒并暂停"),
        Response::Terminate => t!("提醒并结束进程"),
    }
}

fn preset_title(preset: Option<Preset>) -> String {
    match preset {
        Some(Preset::Notify) => t!("仅提醒"),
        Some(Preset::Pause) => t!("自动暂停"),
        Some(Preset::Full) => t!("全自动"),
        None => t!("自定义"),
    }
}

fn page_title(page: &PanelPage) -> String {
    match page {
        PanelPage::Sessions => t!("会话"),
        PanelPage::Performance => t!("性能"),
        PanelPage::Usage => t!("用量"),
    }
}

fn menu_title(item: &MenuItem) -> String {
    match item {
        MenuItem::Waiting => t!("等待处理的会话"),
        MenuItem::Sessions => t!("运行中的会话"),
        MenuItem::Agents => t!("运行中的代理"),
        MenuItem::Workflows => t!("运行中的 workflow"),
        MenuItem::Cpu => t!("会话占用的 CPU"),
        MenuItem::Memory => t!("会话占用的内存"),
        MenuItem::Gpu => t!("会话占用的 GPU"),
        MenuItem::TodayCost => t!("今日费用"),
        MenuItem::TodayTokens => t!("今日 Token"),
    }
}

fn currency_title(currency: &Currency) -> String {
    let name = match currency {
        Currency::Usd => t!("美元"),
        Currency::Cny => t!("人民币"),
        Currency::Eur => t!("欧元"),
        Currency::Jpy => t!("日元"),
        Currency::Twd => t!("新台币"),
        Currency::Try => t!("土耳其里拉"),
        Currency::Krw => t!("韩元"),
        Currency::Thb => t!("泰铢"),
    };
    format!("{} · {name}", currency.code())
}

struct List<'a> {
    app: &'a App,
    now: &'a SettingsState,
    /// 两份设置的 JSON，按路径取值
    plain: Value,
    usage: Value,
    desktop: bool,
    info: &'a AppInfo,
}

/// 只列出所需的一节；`None` 为全部
pub fn list(app: &App, audience: Audience, section: Option<&str>, info: &AppInfo) -> Vec<FormSection> {
    let now = app.settings.get();
    let list = List {
        app,
        now: &now,
        plain: serde_json::to_value(&now.app).unwrap_or_default(),
        usage: serde_json::to_value(&now.usage).unwrap_or_default(),
        desktop: audience == Audience::Desktop,
        info,
    };
    type Make<'a> = fn(&List<'a>) -> FormSection;
    let all: [(&str, Make); 10] = [
        ("appearance", List::appearance),
        ("menuBar", List::menu_bar),
        ("panel", List::panel),
        ("sessions", List::sessions),
        ("alerts", List::alerts),
        ("watch", List::watch),
        ("usage", List::usage),
        ("backups", List::backups),
        // 以下两节只在桌面
        ("phone", List::phone),
        ("general", List::general),
    ];
    let count = if list.desktop { all.len() } else { all.len() - 2 };
    let wanted = all[..count].iter().filter(|(id, _)| section.is_none_or(|section| *id == section));
    wanted.map(|(id, make)| {
        let mut section = make(&list);
        debug_assert_eq!(section.id, *id);
        for group in &mut section.groups {
            group.items.iter_mut().for_each(|item| item.pinned &= list.desktop);
        }
        section.groups.retain(|group| !group.items.is_empty());
        section
    }).collect()
}

impl List<'_> {
    fn at(&self, path: &str) -> FormValue {
        let (root, path) = path.strip_prefix("usage.").map_or((&self.plain, path), |rest| (&self.usage, rest));
        path.split('.').try_fold(root, |value, key| value.get(key)).cloned().unwrap_or(Value::Null).into()
    }

    fn toggle(&self, path: &str, title: String) -> FormItem {
        item(path, title, self.at(path), FormKind::Toggle)
    }

    fn number(&self, path: &str, title: String, range: std::ops::RangeInclusive<i32>, step: i32, unit: String) -> FormItem {
        let value = self.at(path);
        let unit = unit_label(unit, &value);
        item(path, title, value, FormKind::Number { min: *range.start(), max: *range.end(), step, unit, zero: None })
    }

    fn choice(&self, path: &str, title: String, options: Vec<Choice>) -> FormItem {
        item(path, title, self.at(path), FormKind::Choice { options })
    }

    fn names(&self, path: &str, title: String, note: String) -> FormItem {
        item(path, title, self.at(path), FormKind::Names).note(note)
    }

    /// 只写给桌面的说明
    fn desktop(&self, item: FormItem, note: String) -> FormItem {
        if self.desktop { item.note(note) } else { item }
    }

    fn slot(&self, name: FormSlot) -> Option<FormItem> {
        self.desktop.then(|| slot(name))
    }

    fn slots(&self, name: FormSlot) -> FormGroup {
        group(None, self.slot(name).into_iter().collect())
    }

    fn section(&self, id: &str, title: String, summary: String, groups: Vec<FormGroup>) -> FormSection {
        FormSection { id: id.into(), title, summary, groups }
    }

    fn appearance(&self) -> FormSection {
        let look = &self.now.app.appearance;
        let mode = |mode: &AppearanceMode| match mode {
            AppearanceMode::System => t!("跟随系统"),
            AppearanceMode::Light => t!("浅色"),
            AppearanceMode::Dark => t!("深色"),
        };
        // 语言以其自身的名称列出，任何语言下都能认出
        let languages = choices(&[LanguageChoice::System, LanguageChoice::Chinese, LanguageChoice::English], |choice| match choice {
            LanguageChoice::System => t!("跟随系统"),
            LanguageChoice::Chinese => "简体中文".into(), // 不译
            LanguageChoice::English => "English".into(),
        });
        let glass = if self.desktop {
            self.toggle("appearance.glass", t!("液态玻璃")).note(t!("用于侧栏、顶栏、分段选择与面板。系统关闭了透明效果，或使用高对比度时不生效。"))
        } else {
            self.toggle("appearance.glass", t!("{0} 上使用液态玻璃", self.info.device))
        };
        let tint = self.number("appearance.tint", if self.desktop { t!("底色浓度") } else { t!("玻璃的底色浓度") }, 0..=100, 5, "%".into()).note(t!("数值越低越通透，越高文字越清晰。")).when(look.glass);
        let options = themes::all(look).map(|theme| ThemeChoice { value: theme.id.clone(), title: themes::title(theme), light: swatch(&theme.light), dark: swatch(&theme.dark) }).collect();
        let selected = themes::selected(look);
        let accent = item("appearance.accent", t!("强调色"), look.accent.as_deref().map_or(FormValue::Empty(()), FormValue::from), FormKind::Color { fallback: themes::safe(&selected.light.accent) });
        let theme = item("appearance.theme", t!("主题"), selected.id.as_str(), FormKind::Theme { options });
        let found = sources::shared::found(self.info.demo);
        let listed = |tool: &Tool| matches!(tool, Tool::Claude | Tool::Codex | Tool::Antigravity) || found.iter().any(|(_, each)| each == tool);
        let icons = icons::TOOLS.iter().filter(|(_, tool)| listed(tool)).map(|(key, tool)| {
            let value = match look.icons.get(*key).map(String::as_str) {
                None => "app",
                Some(icons::CHOSEN_BUILT_IN) => icons::CHOSEN_BUILT_IN,
                Some(_) => "custom",
            };
            let application = if self.app.icons.has_application(key) { t!("桌面应用的图标") } else { t!("桌面应用（未安装）") };
            let options = vec![option("app", application), option(icons::CHOSEN_BUILT_IN, t!("内置图标")), option("custom", t!("自选图片"))];
            item(&format!("appearance.icons.{key}"), sources::tool_name(*tool).into(), value, FormKind::Icon { tool: (*key).into(), look: self.app.icons.look(key), options })
        });
        let icons = group(t!("工具图标"), icons.collect());
        let first = vec![self.choice("appearance.language", t!("语言"), languages), self.choice("appearance.mode", t!("明暗"), choices(&[AppearanceMode::System, AppearanceMode::Light, AppearanceMode::Dark], mode)), glass, tint];
        let mut groups = vec![group(None, first)];
        if self.desktop {
            groups.push(group(t!("主题"), vec![theme, slot(FormSlot::ThemeActions)]));
            groups.push(group(None, vec![accent]).note(t!("图表、选中底色与强调文字随强调色推算，并按底色调整深浅以保证清晰。")));
            groups.push(icons.note(t!("桌面应用未安装时使用内置图标。自选的图片随设置一同备份与导出，手机页面也使用同样的图标。")));
            // 选用的不是自定义主题时，此处没有内容，页面随即略去
            let own = look.themes.iter().find(|theme| theme.id == look.theme);
            groups.push(group(own.map(|own| t!("自定义“{0}”", own.name)), vec![slot(FormSlot::ThemeEditor)]));
        } else {
            groups.push(group(t!("主题"), vec![theme, accent]).note(t!("手机页面与 {0} 使用同一主题。新建与修改自定义主题须在 {1} 上进行。", self.info.device, self.info.device)));
            groups.push(icons);
        }
        self.section("appearance", t!("外观"), t!("{0}，{1}", themes::title(selected), mode(&look.mode)), groups)
    }

    fn menu_bar(&self) -> FormSection {
        use MenuItem::*;
        let bar = &self.now.app.menu_bar;
        let mut items = vec![Waiting, Sessions, Agents, Workflows, Cpu, Memory, Gpu, TodayCost, TodayTokens];
        // 本机取不到 GPU 占用时不列出；已选的仍列出，以便去掉
        items.retain(|item| *item != Gpu || self.info.abilities.gpu || bar.items.contains(item));
        let order = item("menuBar.items", t!("项目"), self.at("menuBar.items"), FormKind::Order { options: choices(&items, menu_title), minimum: 0, maximum: None });
        let note = match self.info.abilities.tray {
            _ if !self.desktop => t!("“等待处理的会话”仅在有会话等待时出现。"),
            TrayKind::Click => t!("图标上画出等待处理的会话数，没有时为运行中的会话数；以上各项写在悬停提示中。显示 CPU、内存或 GPU 时，会按性能页设定的间隔持续采样。"),
            TrayKind::Menu => t!("各项写在图标旁，“等待处理的会话”仅在有会话等待时出现。显示 CPU、内存或 GPU 时，会按性能页设定的间隔持续采样。"),
            TrayKind::None => t!("当前的桌面环境没有托盘，以上各项不会显示。GNOME 可安装 AppIndicator 扩展。"),
        };
        let mut rest = vec![];
        // 只有 GNOME 的扩展能在图标旁显示文字
        if self.info.abilities.tray == TrayKind::Menu {
            let styles = choices(&[MenuStyle::IconAndValue, MenuStyle::ValueOnly], |style| if *style == MenuStyle::IconAndValue { t!("图标与数值") } else { t!("仅数值") });
            rest.push(self.choice("menuBar.style", t!("样式"), styles));
        }
        rest.push(self.toggle("menuBar.hideZero", t!("数量为零时隐藏该项目")));
        let summary = if bar.items.is_empty() { t!("未显示项目") } else { t!("显示 {0} 项", bar.items.len()) };
        self.section("menuBar", t!("托盘"), summary, vec![group(t!("显示的项目与顺序"), vec![order]).note(note), group(None, rest)])
    }

    fn panel(&self) -> FormSection {
        let panel = &self.now.app.panel;
        let size_title = |name: &str| match name {
            "small" => t!("小"),
            "standard" => t!("标准"),
            "large" => t!("大"),
            _ => t!("特大"),
        };
        let size = settings::FONTS.iter().find(|(_, fonts)| *fonts == panel.fonts).map(|(name, _)| *name);
        let title = size.map_or_else(|| t!("自定义"), size_title);
        let mut sizes: Vec<Choice> = settings::FONTS.iter().map(|(name, _)| option(name, size_title(name))).collect();
        if size.is_none() {
            sizes.push(option("custom", t!("自定义")));
        }
        let pages = choices(&[PanelPage::Sessions, PanelPage::Performance, PanelPage::Usage], page_title);
        let opening = std::iter::once(option("", t!("上次所在的页面"))).chain(choices(&panel.pages, page_title)).collect();
        let opens = panel.opening_page.filter(|page| panel.pages.contains(page)).map(|page| name(&page)).unwrap_or_default();
        let first = vec![
            item("panel.pages", t!("页面"), self.at("panel.pages"), FormKind::Order { options: pages, minimum: 1, maximum: None }),
            item("panel.openingPage", t!("打开面板时显示"), opens.as_str(), FormKind::Choice { options: opening }),
        ];
        let pixels = || t!("像素");
        let mut fonts = group(t!("文字"), vec![
            item("panel.textSize", t!("文字大小"), size.unwrap_or("custom"), FormKind::Choice { options: sizes }),
            self.desktop(self.number("panel.fonts.body", t!("正文"), 11..=26, 1, pixels()), t!("会话与模型的名称、列表中的数值等。")),
            self.number("panel.fonts.note", t!("标签与说明"), 10..=24, 1, pixels()),
            self.desktop(self.number("panel.fonts.figure", t!("合计数值"), 13..=40, 1, pixels()), t!("Tokens、费用、CPU、内存等合计。")),
        ]);
        // 正文较大时，面板不能窄于此
        let narrowest = if self.desktop { (340.0 * f64::from(panel.fonts.body) / 13.0 + 100.0).ceil().max(420.0) as i32 } else { 420 };
        let mut width = self.number("panel.width", t!("面板宽度"), narrowest..=1200, 20, pixels());
        width.value = FormValue::Whole(panel.width.max(narrowest).into());
        let height = self.number("panel.maximumHeight", t!("列表最大高度"), 240..=1600, 40, pixels());
        let refresh = self.number("panel.refreshSeconds", t!("会话刷新间隔"), 1..=60, 1, t!("秒"));
        let today = self.desktop(self.toggle("sessions.showToday", t!("标题旁显示今日用量")), t!("显示哪几项，在“用量”页选择。"));
        let mut groups = vec![group(t!("显示的页面与顺序"), first), group(None, vec![today])];
        if self.desktop {
            fonts = fonts.note(t!("只改变文字，不改变面板宽度、图标与窗口大小。用量统计与设置窗口使用相同的字号。"));
            groups.extend([fonts, group(t!("尺寸"), vec![width, height.note(t!("屏幕较小时自动缩减。"))]), group(t!("刷新"), vec![refresh])]);
        } else {
            groups.extend([fonts, group(t!("尺寸与刷新"), vec![width, height, refresh])]);
        }
        self.section("panel", t!("面板"), t!("文字{0}，每 {1} 秒刷新", title, panel.refresh_seconds), groups)
    }

    fn sessions(&self) -> FormSection {
        let sessions = &self.now.app.sessions;
        let order = |order: &SessionOrder| match order {
            SessionOrder::State => t!("状态"),
            SessionOrder::Name => t!("名称"),
            SessionOrder::Agents => t!("代理数"),
            SessionOrder::Recent => t!("最近变化"),
        };
        let abilities = &self.info.abilities;
        let mut list = vec![
            self.choice("sessions.order", t!("排序依据"), choices(&[SessionOrder::State, SessionOrder::Name, SessionOrder::Agents, SessionOrder::Recent], order)),
            self.toggle("sessions.showIdle", t!("显示空闲的会话")),
            self.toggle("sessions.expandWorkflows", t!("默认展开 workflow")),
        ];
        // 没有能打开会话链接的应用时不列出
        if !abilities.links.is_empty() {
            list.push(self.toggle("sessions.openOnClick", t!("点按会话时在对应应用中打开")));
        }
        list.push(self.number("sessions.quietMinutes", t!("标明没有新输出的代理"), 0..=1440, 1, t!("分钟")).zero(t!("不标明")).note(t!("超过此时长没有新输出时标明。")));
        let mut shown = vec![
            self.toggle("sessions.showSummary", t!("代理合计")),
            self.toggle("sessions.showModel", t!("模型")),
            self.toggle("sessions.showEffort", t!("effort")),
            self.toggle("sessions.showTime", t!("时长与状态")),
            self.toggle("sessions.showTags", t!("Ultracode 与工具标签")),
            self.toggle("sessions.showCommands", t!("后台命令数")),
        ];
        if abilities.cloud {
            shown.push(self.desktop(self.toggle("sessions.showCloud", t!("派出的云端会话")), t!("名称与状态取自 Claude 桌面应用的缓存，可能稍有延迟；点按可在浏览器中打开。")));
        }
        let tool = |path: &str, tool| self.toggle(path, sources::tool_name(tool).into());
        let mut tools = group(t!("工具"), vec![tool("tools.claude", Tool::Claude), tool("tools.codex", Tool::Codex), tool("tools.antigravity", Tool::Antigravity)]);
        let found = sources::shared::found(self.info.demo);
        tools.items.extend(found.iter().map(|(id, each)| tool(&format!("tools.{id}"), *each)));
        if self.desktop {
            let folder = item("tools.claudeFolder", t!("Claude Code 数据目录"), self.at("tools.claudeFolder"), FormKind::Folder { placeholder: "~/.claude".into() });
            tools.items.insert(1, folder.when(self.now.app.tools.claude));
            let mut note = t!("目录留空时使用默认位置，其他工具的目录自动识别。只读取，不修改其中任何内容。");
            let others: Vec<&str> = sources::shared::TOOLS.iter().filter(|each| !found.contains(each)).map(|(_, each)| sources::tool_name(*each)).collect();
            if !others.is_empty() {
                note = sentences([note, t!("用过后自动列出：{0}。", others.join(&t!("、")))]);
            }
            tools = tools.note(if self.info.platform == Platform::Windows { sentences([note, t!("暂不支持 WSL 中的会话。")]) } else { note });
        }
        let by = order(&sessions.order);
        let hidden = self.names("sessions.hidden", t!("隐藏的会话"), t!("每行一个。名称包含所填文字的会话不显示、不计数，也不提醒。"));
        let summary = if sessions.show_idle { t!("按{0}排序", by) } else { t!("按{0}排序，不显示空闲", by) };
        self.section("sessions", t!("会话"), summary, vec![group(t!("列表"), list), group(t!("显示的内容"), shown), group(None, vec![hidden]), tools])
    }

    fn alerts(&self) -> FormSection {
        let (alerts, quiet) = (&self.now.app.alerts, self.now.app.sessions.quiet_minutes);
        let kinds = [
            (alerts.question, t!("提问")),
            (alerts.permission, t!("授权")),
            (alerts.finished, t!("运行结束")),
            (alerts.workflow_finished, t!("workflow 结束")),
            (alerts.limited, t!("受限")),
            (alerts.quiet, t!("无输出")),
        ];
        let sounds: Vec<Choice> = [option("default", t!("系统默认")), option("", t!("无"))].into_iter().chain(self.app.system.notifications.state().sounds).collect();
        let sound = |path: &str, title: String| self.choice(path, title, sounds.clone());
        let kinds: Vec<String> = kinds.into_iter().filter(|(on, _)| *on).map(|(_, title)| title).collect();
        let action = vec![
            self.toggle("alerts.question", t!("会话提问时")),
            self.toggle("alerts.permission", t!("会话请求授权时")),
            self.number("alerts.waitingDelay", t!("等待多久后提醒"), 0..=600, 1, t!("秒")).zero(t!("立即")),
            self.number("alerts.repeatMinutes", t!("未处理时再次提醒"), 0..=1440, 1, t!("分钟")).zero(t!("不重复")),
            sound("alerts.waitingSound", t!("提示音")),
        ];
        let silent = if quiet == 0 { t!("“会话”页设为不标明，因此不会提醒。") } else { t!("时长在“会话”页设定，目前为 {0} 分钟。", quiet) };
        let progress = vec![
            self.toggle("alerts.finished", t!("会话运行结束时")).note(t!("回复、代理与后台命令全部结束。正在监听端口的服务不计在内。")),
            self.toggle("alerts.finishedIgnoresCommands", t!("回复结束即提醒，不等待后台命令")).when(alerts.finished),
            self.number("alerts.minimumRunMinutes", t!("运行多久以上才提醒"), 0..=1440, 1, t!("分钟")).zero(t!("不限")).when(alerts.finished),
            self.toggle("alerts.workflowFinished", t!("workflow 结束时")),
            self.toggle("alerts.limited", t!("代理受限停下时")).note(t!("多为达到用量上限。")),
            self.toggle("alerts.quiet", t!("代理长时间没有新输出时")).pinned(silent).when(quiet > 0),
            sound("alerts.finishedSound", t!("提示音")),
        ];
        let mut performance = group(None, vec![sound("alerts.performanceSound", t!("性能预警与干预的提示音"))]);
        if self.desktop {
            performance = performance.note(t!("哪些情况需要预警，在“性能与干预”页设定。"));
        }
        let mut calm = vec![];
        // 有的桌面环境无法得知前台是哪个应用
        if self.info.abilities.frontmost {
            calm.push(self.toggle("alerts.skipWhenFrontmost", t!("对应应用在前台时不提醒")));
        }
        calm.push(self.toggle("alerts.quietHours", t!("按时段免打扰")));
        if alerts.quiet_hours {
            calm.extend([
                item("alerts.quietFrom", t!("开始"), self.at("alerts.quietFrom"), FormKind::Time),
                item("alerts.quietTo", t!("结束"), self.at("alerts.quietTo"), FormKind::Time),
                self.toggle("alerts.urgentInQuietHours", t!("内存告急与自动干预仍然通知")),
            ]);
        }
        calm.push(self.names("alerts.muted", t!("静音的会话"), t!("每行一个。名称包含所填文字的会话不发出提醒。")));
        let summary = if kinds.is_empty() { t!("已全部关闭") } else { kinds.join(&t!("、")) };
        self.section("alerts", t!("提醒"), summary, vec![self.slots(FormSlot::NotifyStatus), group(t!("需要操作"), action), group(t!("运行情况"), progress), performance, group(t!("免打扰"), calm)])
    }

    /// 本机不能自动干预时，只列出提醒的条件；设置中的处理方式原样保留，显示为“仅提醒”
    fn watch(&self) -> FormSection {
        use Response::*;
        let watch = &self.now.app.watch;
        let intervenes = self.info.abilities.intervene;
        let offered = |all: &[Response]| all.iter().copied().filter(|value| intervenes || !value.intervenes()).filter(|value| *value != Pause || self.info.abilities.pause).collect::<Vec<_>>();
        let response = |path: &str, title: String, value: Response, all: &[Response]| {
            let offered = offered(all);
            let shown = if offered.contains(&value) { value } else { Notify };
            item(path, title, name(&shown).as_str(), FormKind::Choice { options: choices(&offered, response_title) })
        };
        let method = || t!("处理方式");
        let act = [Ignore, Notify, Pause, Terminate];
        let megabytes = 1_048_576;
        let mut groups = vec![self.slots(FormSlot::NotifyStatus)];

        let preset = settings::preset(watch);
        let mut presets: Vec<Choice> = Preset::ALL.into_iter().map(|preset| option(preset.key(), preset_title(Some(preset)))).collect();
        if preset.is_none() {
            presets.push(option("custom", t!("自定义")));
        }
        groups.push(if intervenes {
            let quick = item("watch.preset", t!("自动干预"), preset.map_or("custom", Preset::key), FormKind::Choice { options: presets });
            group(None, vec![quick]).note(if self.desktop {
                t!("快捷设置，会改写以下各项的处理方式；也可逐项调整。干预仅涉及 Claude Code 会话执行的命令，不涉及会话自身、MCP 服务和其他应用；Codex、Antigravity 与已关闭的会话只提醒。暂停与结束均会通知，并记入性能页。结束进程会丢失其未保存的结果。")
            } else {
                t!("会改写以下各项的处理方式；也可逐项调整。结束进程会丢失其未保存的结果。")
            })
        } else {
            let only = item("watch.preset", t!("自动干预"), Preset::Notify.key(), FormKind::Choice { options: presets.drain(..1).collect() });
            group(None, vec![only.when(false).pinned(t!("目前不能在本系统上可靠地暂停进程，因此只提醒，不自动干预。可在性能页手动结束进程。"))])
        });

        let mut leak = vec![
            response("watch.leak", method(), watch.leak, &act),
            self.number("watch.leakMinutes", t!("观察时长"), 1..=240, 1, t!("分钟")),
            self.number("watch.leakGrowthMB", t!("增长超过"), 64..=megabytes, 256, "MB".into()),
            self.number("watch.leakGrowthPercent", t!("且增幅超过"), 0..=1000, 10, "%".into()),
        ];
        if intervenes {
            leak.push(self.toggle("watch.leakOnlyWhenTight", t!("仅在必要时干预")).note(t!("系统内存吃紧、超过上限，或即将用尽时才干预；关闭后，一经发现即干预。")));
            if watch.leak_only_when_tight {
                leak.push(self.number("watch.leakExhaustMinutes", t!("预计多久内用尽时视为必要"), 1..=1440, 1, t!("分钟")));
            }
        }
        let idle = if self.desktop { t!("父进程已退出，且连同下级进程几乎不占用 CPU 与 GPU。正在监听端口的服务除外。") } else { t!("父进程已退出，且几乎不占用 CPU 与 GPU。正在监听端口的服务除外。") };
        let mut leftover = vec![
            response("watch.leftover", method(), watch.leftover, &act),
            self.number("watch.leftoverMinutes", t!("闲置超过"), 1..=1440, 1, t!("分钟")).note(idle),
            self.number("watch.leftoverMB", t!("同名进程合计占用超过"), 16..=megabytes, 256, "MB".into()),
        ];
        if intervenes {
            leftover.push(self.toggle("watch.leftoverOnlyWhenTight", t!("仅在内存吃紧或超过上限时干预")));
        }
        // 首项决定其余各项是否有意义
        let depending = |mut items: Vec<FormItem>, on: bool| {
            items.iter_mut().skip(1).for_each(|item| item.enabled &= on);
            items
        };
        groups.push(group(t!("内存持续增长（疑似泄漏）"), depending(leak, watch.leak != Ignore)));
        groups.push(group(t!("残留进程"), depending(leftover, watch.leftover != Ignore)));

        let mut limits = vec![
            self.number("watch.totalLimitGB", t!("全部会话合计"), 0..=2048, 1, "GB".into()).zero(t!("不限")),
            self.number("watch.sessionLimitGB", t!("单个会话"), 0..=2048, 1, "GB".into()).zero(t!("不限")),
        ];
        if intervenes {
            limits.push(response("watch.sessionLimit", t!("单个会话超过上限时"), watch.session_limit, &[Notify, Pause, Terminate]).when(watch.session_limit_gb > 0));
        }
        let installed = self.info.memory >> 30;
        groups.push(group(t!("内存上限"), limits).note(if intervenes {
            t!("本机内存为 {0} GB。合计超过上限时，按上面两节的设置处理残留进程与持续增长的进程。", installed)
        } else {
            t!("本机内存为 {0} GB。", installed)
        }));

        let mut shortage = vec![response("watch.shortage", method(), watch.shortage, &act)];
        if intervenes {
            shortage.push(self.number("watch.criticalMinimumMB", t!("只处理占用超过此值的进程"), 64..=megabytes, 512, "MB".into()).when(watch.shortage.intervenes()));
        }
        groups.push(group(t!("系统内存告急"), shortage));
        let spinning = if self.desktop {
            t!("启动进程的命令已经结束，进程仍占用处理器，且没有写入文件。会话正在执行的编译、测试等命令不在此列。")
        } else {
            t!("命令已经结束，进程仍占用处理器，且没有写入文件。")
        };
        let cpu = vec![
            response("watch.cpu", method(), watch.cpu, &act),
            self.number("watch.cpuPercent", t!("占用一个核心的比例超过"), 10..=100, 5, "%".into()).note(spinning),
            self.number("watch.cpuMinutes", t!("持续"), 1..=240, 1, t!("分钟")),
        ];
        groups.push(group(t!("处理器空转"), depending(cpu, watch.cpu != Ignore)));
        if self.info.abilities.gpu {
            let gpu = vec![
                response("watch.gpu", method(), watch.gpu, &act),
                self.number("watch.gpuPercent", t!("占用超过"), 10..=100, 5, "%".into()),
                self.number("watch.gpuMinutes", t!("持续"), 1..=240, 1, t!("分钟")),
            ];
            groups.push(group(t!("图形处理器持续占满"), depending(gpu, watch.gpu != Ignore)));
        }
        if intervenes {
            let grace = if self.desktop { t!("其间进程处于暂停状态，可选择继续运行；期满时内存已不再吃紧的，不结束。") } else { t!("其间进程处于暂停状态，可选择继续运行。") };
            let mut exceptions = group(t!("限制与例外"), vec![
                self.number("watch.graceSeconds", t!("结束前的等待时间"), 0..=300, 5, t!("秒")).zero(t!("立即")).note(grace),
                self.number("watch.maximumPauses", t!("半小时内最多暂停"), 0..=100, 1, t!("次")),
                self.number("watch.maximumTerminations", t!("半小时内最多结束"), 0..=100, 1, t!("次")),
                self.names("watch.protectedProcesses", t!("不干预的进程"), t!("每行一个。名称包含所填文字的进程只提醒、不干预。")),
                self.names("watch.protectedSessions", t!("不干预的会话"), t!("每行一个。名称包含所填文字的会话只提醒、不干预。")),
            ]);
            if self.desktop {
                exceptions = exceptions.note(t!("正在监听端口的服务至多暂停，除非其自身的内存持续增长。"));
            }
            groups.push(exceptions);
        }
        groups.push(group(t!("采样与记录"), vec![
            self.number("watch.sampleSeconds", t!("采样间隔"), 1..=300, 1, t!("秒")),
            self.number("watch.openSampleSeconds", t!("性能页打开时的采样间隔"), 1..=60, 1, t!("秒")),
            self.number("watch.logCount", t!("性能页保留的干预记录"), 10..=10_000, 10, tc!("条", "记录")),
        ]));
        let title = preset_title(if intervenes { preset } else { Some(Preset::Notify) });
        let summary = if watch.total_limit_gb > 0 { t!("{0}，上限 {1} GB", title, watch.total_limit_gb) } else { title };
        self.section("watch", t!("性能与干预"), summary, groups)
    }

    fn usage(&self) -> FormSection {
        let stats = &self.now.usage;
        let foreign = stats.currency != Currency::Usd;
        let mut source = vec![self.desktop(self.toggle("usage.autoSync", t!("自动扫描会话日志")), t!("各应用写在本机的会话记录。本应用只从中读取用量，不会修改原文件。"))];
        if stats.auto_sync {
            source.push(self.number("usage.refreshInterval", t!("用量窗口打开时的扫描间隔"), 5..=3600, 5, t!("秒")));
            source.push(self.number("usage.backgroundMinutes", t!("其他时候的扫描间隔"), 1..=1440, 5, t!("分钟")));
        }
        source.push(self.number("usage.retainDays", t!("请求明细保留"), 1..=3650, 10, t!("天")).note(t!("更早的请求只保留每日合计，费用与用量统计不受影响。缩短后，较早的明细随即清除。")));
        let mut source = group(t!("数据来源"), source);
        if self.desktop {
            let names: Vec<String> = USAGE_APPS.iter().map(|app| app_name(app)).collect();
            let timing = if stats.auto_sync { t!("启动时与打开用量窗口时各扫描一次，之后按以下间隔扫描。") } else { t!("自动扫描已关闭，仅在点击“立即同步”时扫描。") };
            source = source.note(sentences([t!("覆盖 {0} 个应用：{1}。", names.len(), names.join(&t!("、"))), timing]));
        }

        let currencies = choices(&Currency::ALL, currency_title);
        let mut shown = vec![self.choice("usage.currency", t!("币种"), currencies)];
        let origins = choices(&[RateSource::Auto, RateSource::Manual], |source| if *source == RateSource::Auto { t!("自动获取") } else { t!("手动填写") });
        if foreign || !self.desktop {
            shown.push(self.choice("usage.rateSource", t!("汇率来源"), origins).when(foreign));
        }
        if foreign && stats.rate_source == RateSource::Manual {
            let rate = item("usage.rate", t!("1 美元折合"), FormValue::Real(stats.rate(stats.currency)), FormKind::Rate { unit: stats.currency.code().into() });
            shown.push(self.desktop(rate, t!("手动填写，仅用于换算显示；费用仍按美元记录。将指针停留在换算后的金额上，可查看美元原值。")));
        }
        // 自动获取时才有内容，由界面判断
        shown.extend(self.slot(FormSlot::RateStatus));
        let today = choices(&[TodayItem::Cost, TodayItem::Tokens, TodayItem::Requests, TodayItem::HitRate], |item| match item {
            TodayItem::Cost => t!("金额"),
            TodayItem::Tokens => t!("Token"),
            TodayItem::Requests => t!("请求数"),
            TodayItem::HitRate => t!("缓存命中率"),
        });
        shown.push(item("usage.todayItems", t!("面板今日用量"), self.at("usage.todayItems"), FormKind::Order { options: today, minimum: 0, maximum: Some(TODAY_LIMIT as u32) }).note(t!("显示在面板的标题旁，最多选择 {0} 项；全部取消时不显示。", TODAY_LIMIT)));
        let charts = choices(&[TrendChart::Bar, TrendChart::Area], |chart| if *chart == TrendChart::Bar { t!("柱形图") } else { t!("曲线面积图") });
        shown.push(self.choice("usage.trendChart", t!("趋势图样式"), charts));
        self.section("usage", t!("用量"), t!("{0}，明细保留 {1} 天", stats.currency.code(), stats.retain_days), vec![source, self.slots(FormSlot::UsageActions), group(t!("显示"), shown)])
    }

    fn backups(&self) -> FormSection {
        let backups = &self.now.app.backups;
        let schedule = |schedule: &BackupSchedule| match schedule {
            BackupSchedule::Off => tc!("关闭", "状态"),
            BackupSchedule::Hourly => t!("每小时"),
            BackupSchedule::Daily => t!("每天"),
            BackupSchedule::Weekly => t!("每周"),
        };
        let options = choices(&[BackupSchedule::Off, BackupSchedule::Hourly, BackupSchedule::Daily, BackupSchedule::Weekly], schedule);
        let mut automatic = self.choice("backups.schedule", t!("自动备份"), options);
        // 桌面版没有默认的位置
        let unset = backups.folder.is_empty();
        if unset {
            automatic = automatic.pinned(if self.desktop { t!("选择位置后才会进行。") } else { t!("须先在 {0} 上选择备份的位置。", self.info.device) });
        }
        let mut first = vec![automatic];
        if self.desktop {
            first.push(item("backups.folder", t!("位置"), self.at("backups.folder"), FormKind::Folder { placeholder: t!("尚未选择") }).note(t!("可选同步盘中的文件夹，由其自行上传。")));
        }
        first.push(self.number("backups.keep", t!("保留最近"), 1..=365, 1, t!("份")).note(t!("更早的备份将被删除，仅限本机建立的。")));
        let content = vec![self.toggle("backups.settings", t!("设置")), self.toggle("backups.usage", t!("用量数据与模型定价")), self.toggle("backups.history", t!("干预记录"))];
        let summary = match backups.schedule {
            BackupSchedule::Off => t!("未开启自动备份"),
            _ if unset => t!("尚未选择位置"),
            ref other => schedule(other),
        };
        let items = group(t!("已有的备份"), self.slot(FormSlot::BackupItems).into_iter().collect());
        self.section("backups", t!("备份"), summary, vec![group(None, first), group(t!("备份的内容"), content), self.slots(FormSlot::BackupActions), items])
    }

    fn phone(&self) -> FormSection {
        let phone = &self.now.app.phone;
        let mut about = t!("连接同一局域网的手机可用浏览器查看会话、性能与用量，并修改设置。连接以 HTTPS 加密，用通行密钥登录。");
        if self.info.platform == Platform::Windows {
            about = sentences([about, t!("首次开启时，Windows 会询问是否允许访问网络，请允许专用网络；若点了“取消”，手机将无法连接，可在此处修复。")]);
        }
        let mut groups = vec![group(None, vec![self.toggle("phone.enabled", t!("允许手机访问")), slot(FormSlot::PhoneStatus)]).note(about)];
        if phone.enabled {
            let when = choices(&[PhoneNotify::Always, PhoneNotify::Away, PhoneNotify::Off], |when| match when {
                PhoneNotify::Always => t!("始终"),
                PhoneNotify::Away => t!("仅在离开电脑时"),
                PhoneNotify::Off => tc!("关闭", "状态"),
            });
            let forward = self.choice("phone.notify", t!("发送到手机"), when).note(t!("本机的通知同时发到手机，不在同一局域网也能收到。离开指屏幕已锁定，或五分钟没有键盘与鼠标操作。"));
            groups.push(group(t!("手机"), vec![slot(FormSlot::PhoneDevices)]));
            groups.push(group(t!("通知"), vec![forward]).note(t!("须先在手机的页面中允许通知；iPhone 须从主屏幕打开页面。内容加密后经 Apple 或 Google 的推送服务转交，对方无法读取。")));
        }
        groups.push(group(t!("选项"), vec![
            self.toggle("phone.canChange", t!("允许手机修改设置")).note(t!("关闭后，手机只能查看。")),
            self.number("phone.port", t!("端口"), 1024..=65534, 1, String::new()).note(t!("添加手机时，下载证书的网页使用其后的一个端口。")),
            self.number("phone.loginDays", t!("登录有效期"), 1..=365, 1, t!("天")).note(t!("登录后在此期间不需再次验证。")),
        ]));
        self.section("phone", t!("手机访问"), String::new(), groups)
    }

    fn general(&self) -> FormSection {
        let one = |title: String, name: FormSlot| group(title, vec![slot(name)]);
        let file = one(t!("设置文件"), FormSlot::SettingsFile).note(t!("包含本应用与用量统计的全部设置，不含用量数据。"));
        let modes = choices(&[UpdateMode::Install, UpdateMode::Notify, UpdateMode::Off], |mode| match mode {
            UpdateMode::Install => t!("自动安装"),
            UpdateMode::Notify => t!("仅提醒"),
            UpdateMode::Off => tc!("关闭", "状态"),
        });
        let updates = group(t!("更新"), vec![self.choice("updates.mode", t!("自动更新"), modes), slot(FormSlot::Updates)])
            .note(t!("自动安装时，等到没有打开的面板与窗口、没有已暂停的进程，再更换应用并重新启动。版本信息与安装包取自 sakimizuki.accr.cc，下载过慢时另从 GitHub 取得安装包；不发送任何数据。"));
        self.section("general", t!("通用"), String::new(), vec![one(t!("启动"), FormSlot::LoginItem), updates, file, one(t!("数据"), FormSlot::DataFolder), one(t!("关于"), FormSlot::About)])
    }
}
