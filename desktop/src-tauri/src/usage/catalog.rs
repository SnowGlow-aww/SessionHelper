//! 价格目录（models.dev 与 modelinfo.dev）：载入、筛选、勾选与同步。移植自原版 `ModelCatalog.swift`、`CatalogSync.swift`，
//! 其来源为 cc-switch（MIT）的 src/lib/{modelsDev,modelInfoDev,modelsDevPricing,modelsDevAutoSync}.ts。

use super::client::{Client, Price, SyncConfig};
use super::format;
use super::web::Fetch;
use crate::contract::{CatalogConfig, CatalogEntry, CatalogPage, CatalogPick, CatalogPurpose, CatalogQuery, CatalogSource, Choice, Millis};
use crate::t;
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};

const PREFIX: &str = "modelinfo:";

impl CatalogSource {
    pub fn name(self) -> &'static str {
        match self {
            CatalogSource::ModelsDev => "models.dev",
            CatalogSource::ModelInfoDev => "modelinfo.dev",
        }
    }

    /// 所选模型的键是否属于本目录
    fn owns(self, key: &str) -> bool {
        key.starts_with(PREFIX) == (self == CatalogSource::ModelInfoDev)
    }
}

/// 目录中的一个模型。单价为每百万 Token 的美元数
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub key: String,
    pub provider: String,
    pub provider_name: String,
    pub id: String,
    /// 写入价格表时的编号
    pub normalized: String,
    pub name: String,
    pub released: String,
    pub input: f64,
    pub output: f64,
    /// None 表示目录没有公布此项价格，不等于免费
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

// ───────────── 获取与解析 ─────────────

/// 会阻塞
pub fn fetch(source: CatalogSource, get: &Fetch) -> Result<Vec<Model>, String> {
    let load = |url: &str| get(url).map_err(|reason| t!("无法从 {0} 获取数据：{1}", source.name(), reason));
    let found = match source {
        CatalogSource::ModelsDev => models_dev(&load("https://models.dev/api.json")?),
        CatalogSource::ModelInfoDev => {
            let models = load("https://modelinfo.dev/v1/models")?;
            // 供应商名称仅用于显示，取不到时以供应商的编号代替
            model_info(&models, load("https://modelinfo.dev/v1/vendors").ok().as_deref())
        }
    };
    found.ok_or_else(|| t!("{0} 返回的内容无法解析", source.name()))
}

pub fn models_dev(data: &[u8]) -> Option<Vec<Model>> {
    let Value::Object(providers) = serde_json::from_slice(data).ok()? else { return None };
    let mut models = vec![];
    for (provider, value) in &providers {
        for (id, model) in value["models"].as_object().into_iter().flatten() {
            if text(&model["status"]).is_some_and(|status| status.eq_ignore_ascii_case("deprecated")) || !is_textual(id, model) {
                continue;
            }
            let cost = &model["cost"];
            let (input, output, normalized) = (cost["input"].as_f64(), cost["output"].as_f64(), normalized(id));
            if input.is_none() && output.is_none() || normalized.is_empty() {
                continue;
            }
            models.push(Model {
                key: format!("{provider}/{id}"),
                provider: provider.clone(),
                provider_name: text(&value["name"]).unwrap_or(provider).into(),
                id: id.clone(),
                normalized,
                name: text(&model["name"]).unwrap_or(id).into(),
                released: model["release_date"].as_str().unwrap_or_default().into(),
                input: input.unwrap_or(0.0),
                output: output.unwrap_or(0.0),
                cache_read: Some(cost["cache_read"].as_f64().unwrap_or(0.0)),
                cache_write: Some(cost["cache_write"].as_f64().unwrap_or(0.0)),
            });
        }
    }
    Some(sorted(models))
}

pub fn model_info(models: &[u8], vendors: Option<&[u8]>) -> Option<Vec<Model>> {
    fn items(data: &[u8]) -> Option<Vec<Value>> {
        match serde_json::from_slice::<Value>(data).ok()?.get_mut("data")?.take() {
            Value::Array(list) => Some(list.into_iter().filter(Value::is_object).collect()),
            _ => None,
        }
    }
    let list = items(models)?;
    let vendors = vendors.and_then(items).unwrap_or_default();
    let names: HashMap<&str, &str> = vendors.iter().filter_map(|vendor| Some((text(&vendor["id"])?, trimmed(&vendor["name"])?))).collect();
    let mut found = vec![];
    for model in &list {
        let Some(id) = model["id"].as_str().filter(|id| !id.trim().is_empty()) else { continue };
        let info = &model["info"];
        if text(&info["status"]).is_some_and(|status| ["deprecated", "retired"].contains(&status.to_lowercase().as_str())) || !is_textual(id, model) {
            continue;
        }
        let apis = strings(&model["api"]["types"]);
        if !apis.is_empty() && !apis.iter().any(|api| ["chat", "responses", "messages", "completions", "generate", "interactions"].contains(&api.as_str())) {
            continue;
        }
        let price = model["prices"].as_array().into_iter().flatten().find(|price| {
            text(&price["currency"]).is_some_and(|currency| currency.eq_ignore_ascii_case("USD")) && price["unit"] == "1M_tokens" && (price["input"].is_number() || price["output"].is_number())
        });
        let (Some(price), normalized) = (price, normalized(id)) else { continue };
        if normalized.is_empty() {
            continue;
        }
        let provider = trimmed(&model["owned_by"]).unwrap_or("unknown");
        found.push(Model {
            key: format!("{PREFIX}{provider}/{id}"),
            provider: provider.into(),
            provider_name: names.get(provider).copied().unwrap_or(provider).into(),
            id: id.into(),
            normalized,
            name: trimmed(&model["name"]).unwrap_or(id).into(),
            released: info["release_date"].as_str().unwrap_or_default().into(),
            input: price["input"].as_f64().unwrap_or(0.0),
            output: price["output"].as_f64().unwrap_or(0.0),
            cache_read: price["cache_read"].as_f64(),
            cache_write: price["cache_write"].as_f64(),
        });
    }
    Some(sorted(found))
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn trimmed(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty())
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect()
}

/// 只要输出文字的模型：名称中没有图像、语音等字样，且没有写明另有其他输出
fn is_textual(id: &str, model: &Value) -> bool {
    const MARKERS: [&str; 9] = ["audio", "deprecated", "embedding", "image", "moderation", "realtime", "transcribe", "tts", "video"];
    const OUTPUTS: [&str; 6] = ["3d", "audio", "embedding", "image", "score", "video"];
    let searchable = format!("{id} {}", text(&model["name"]).unwrap_or_default()).to_lowercase();
    let output = strings(&model["modalities"]["output"]);
    let only = output.is_empty() || output.iter().any(|kind| kind == "text") && !output.iter().any(|kind| OUTPUTS.contains(&kind.as_str()));
    only && !MARKERS.iter().any(|marker| searchable.contains(marker))
}

/// 最新发布的在前。日期与名称都相同时依次按供应商与模型的编号排列，使同样的数据总是得到同样的次序
fn sorted(mut models: Vec<Model>) -> Vec<Model> {
    models.sort_by(|a, b| b.released.cmp(&a.released).then_with(|| by_name(&a.name, &b.name)).then_with(|| (&a.provider, &a.id).cmp(&(&b.provider, &b.id))));
    models
}

/// 名称的次序，与原版所用的英文排序规则相同：标点先于数字，数字先于字母，不分大小写；其余相同时小写在前
pub fn by_name(a: &str, b: &str) -> Ordering {
    fn weight(c: char) -> u32 {
        const ORDER: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789";
        match ORDER.find(c) {
            Some(place) => place as u32,
            None if c.is_ascii_alphabetic() => 100 + u32::from(c.to_ascii_lowercase()),
            None => 1000 + u32::from(c),
        }
    }
    a.chars().map(weight).cmp(b.chars().map(weight)).then_with(|| a.chars().map(char::is_uppercase).cmp(b.chars().map(char::is_uppercase)))
}

// ───────────── 编号与价格的写法 ─────────────

/// 去掉命名空间前缀（vendor/）、冒号后缀与 [1m] 标记并改为小写，使同一模型在不同供应商处的写法一致
pub fn normalized(id: &str) -> String {
    let last = id.rsplit('/').next().unwrap_or_default();
    let base = last.split(':').next().unwrap_or_default();
    let name = base.trim().replace('@', "-").to_lowercase();
    match name.strip_suffix("[1m]") {
        Some(rest) => rest.trim().into(),
        None => name,
    }
}

/// 写入价格表的十进制文字：最多六位小数，不使用科学计数法
pub fn price(value: f64) -> String {
    if value > 0.0 && value < 1e12 { format::trimmed(value, 6) } else { "0".into() }
}

// ───────────── 常用模型与同步范围 ─────────────

/// 供应商在两个目录中的编号，与模型编号的开头
const FAMILIES: [(&str, &str, &[&str]); 11] = [
    ("anthropic", "anthropic", &["claude-"]),
    ("openai", "openai", &["gpt-", "o1-", "o3-", "o4-"]),
    ("google", "google", &["gemini-"]),
    ("xai", "xai", &["grok-"]),
    ("deepseek", "deepseek", &["deepseek-"]),
    ("alibaba", "alibaba", &["qwen"]),
    ("xiaomi", "xiaomi", &["mimo-"]),
    ("longcat", "meituan", &["longcat-"]),
    ("moonshotai", "moonshot", &["kimi-"]),
    ("minimax-cn", "minimax", &["minimax-m"]),
    ("zai", "zhipu", &["glm-"]),
];
const FAMILY_LIMIT: usize = 6;
/// 行业版与通用版同价且成批发布，计入会占满每个系列的名额；仍可手动选择
const INDUSTRIES: [&str; 2] = ["-healthcare", "-legal"];

/// 每个系列取最近发布的几个模型
pub fn common(models: &[Model], source: CatalogSource) -> Vec<&Model> {
    let family = |(dev, info, prefixes): &(&str, &str, &[&str])| {
        let provider = if source == CatalogSource::ModelsDev { *dev } else { *info };
        let fits = |model: &&Model| {
            let id = model.id.to_lowercase();
            model.provider == provider && prefixes.iter().any(|prefix| id.starts_with(prefix)) && !INDUSTRIES.iter().any(|suffix| id.ends_with(suffix))
        };
        models.iter().filter(fits).take(FAMILY_LIMIT).collect::<Vec<_>>()
    };
    FAMILIES.iter().flat_map(family).collect()
}

/// 取消勾选常用模型是为了保留本地价格。价格表中每个规范化的编号只有一行、不分目录，因此在一个目录中取消勾选的模型，更换目录后同样不会自动同步
fn excluded_ids<'a>(keys: impl IntoIterator<Item = &'a String>) -> HashSet<String> {
    keys.into_iter().map(|key| normalized(key)).collect()
}

/// 按设置会随自动同步更新的模型
pub fn chosen<'a>(models: &'a [Model], config: &SyncConfig, source: CatalogSource) -> Vec<&'a Model> {
    let explicit: HashSet<&String> = config.selected_model_keys.iter().collect();
    let excluded = excluded_ids(&config.excluded_common_model_keys);
    let common: HashSet<&String> = if config.include_common_models { common(models, source).into_iter().map(|model| &model.key).collect() } else { HashSet::new() };
    models.iter().filter(|model| explicit.contains(&model.key) || common.contains(&model.key) && !excluded.contains(&model.normalized)).collect()
}

/// 转为要写入的价格；同一规范化的编号只取第一个。未公布的缓存价格沿用现有的，没有时才写 0
pub fn prices<'a>(models: impl IntoIterator<Item = &'a Model>, current: &[Price]) -> Vec<Price> {
    let mut known: HashMap<&str, &Price> = HashMap::new();
    for price in current {
        known.entry(&price.model_id).or_insert(price);
    }
    let mut seen = HashSet::new();
    let convert = |model: &Model| {
        let row = known.get(model.normalized.as_str());
        let kept = |value: Option<f64>, own: fn(&Price) -> &String| value.map(price).or_else(|| row.map(|row| own(row).clone())).unwrap_or_else(|| "0".into());
        Price {
            model_id: model.normalized.clone(),
            display_name: model.name.clone(),
            input_cost_per_million: price(model.input),
            output_cost_per_million: price(model.output),
            cache_read_cost_per_million: kept(model.cache_read, |row| &row.cache_read_cost_per_million),
            cache_creation_cost_per_million: kept(model.cache_write, |row| &row.cache_creation_cost_per_million),
        }
    };
    models.into_iter().filter(|model| seen.insert(model.normalized.clone())).map(convert).collect()
}

/// 有未公布的缓存价格时，先读取现有价格以便沿用
pub fn resolve(client: &Client, models: &[&Model]) -> Result<Vec<Price>, String> {
    let incomplete = models.iter().any(|model| model.cache_read.is_none() || model.cache_write.is_none());
    Ok(prices(models.iter().copied(), &if incomplete { client.pricing()? } else { vec![] }))
}

// ───────────── 设置与勾选 ─────────────

impl From<&SyncConfig> for CatalogConfig {
    fn from(config: &SyncConfig) -> Self {
        CatalogConfig {
            source: config.source,
            auto_sync: config.auto_sync_enabled,
            include_common: config.include_common_models,
            selected: config.selected_model_keys.clone(),
            excluded: config.excluded_common_model_keys.clone(),
        }
    }
}

/// “选择模型”对话框中的勾选状态
#[derive(Clone, Debug)]
pub struct Selection {
    source: CatalogSource,
    include_common: bool,
    /// 只含当前目录的
    pub selected: BTreeSet<String>,
    /// 两个目录的排除记录都保留：排除按模型的编号生效，不分目录
    pub excluded: BTreeSet<String>,
    /// 常用模型的键与规范化的编号
    common: Vec<(String, String)>,
}

impl Selection {
    /// models 为当前目录的全部内容；尚未载入时为空，此时没有常用模型
    pub fn new(config: &CatalogConfig, models: &[Model]) -> Self {
        Selection {
            source: config.source,
            include_common: config.include_common,
            selected: config.selected.iter().filter(|key| config.source.owns(key)).cloned().collect(),
            excluded: config.excluded.iter().cloned().collect(),
            common: common(models, config.source).into_iter().map(|model| (model.key.clone(), model.normalized.clone())).collect(),
        }
    }

    fn is_common(&self, key: &str) -> bool {
        self.common.iter().any(|(known, _)| known == key)
    }

    /// 实际会同步的模型：手动选择的，加上未被排除的常用模型
    pub fn effective(&self) -> BTreeSet<String> {
        let mut keys = self.selected.clone();
        if self.include_common {
            let excluded = excluded_ids(&self.excluded);
            keys.extend(self.common.iter().filter(|(_, id)| !excluded.contains(id)).map(|(key, _)| key.clone()));
        }
        keys
    }

    pub fn toggle(&mut self, key: &str) {
        if !self.effective().contains(key) {
            return self.select([key]);
        }
        self.selected.remove(key);
        if self.include_common && self.is_common(key) {
            self.excluded.insert(key.into());
        } else {
            self.excluded.remove(key);
        }
    }

    pub fn select<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        for key in keys {
            self.selected.insert(key.into());
            self.excluded.remove(key);
        }
    }

    pub fn deselect<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        for key in keys {
            self.selected.remove(key);
            if self.include_common && self.is_common(key) {
                self.excluded.insert(key.into());
            }
        }
    }

    /// 写回设置；另一目录中已选择的模型原样保留
    pub fn apply(self, config: &mut CatalogConfig) {
        let others = config.selected.drain(..).filter(|key| !self.source.owns(key));
        config.selected = others.chain(self.selected).collect::<BTreeSet<_>>().into_iter().collect();
        config.excluded = self.excluded.into_iter().collect();
        config.include_common = self.include_common;
    }
}

/// 名称、编号或供应商中含有所输入的文字，不分大小写
fn matching<'a>(models: &'a [Model], query: &CatalogQuery) -> Vec<&'a Model> {
    let needle = query.text.trim().to_lowercase();
    let contains = |model: &Model| [&model.id, &model.normalized, &model.name, &model.provider_name].into_iter().any(|text| text.to_lowercase().contains(&needle));
    models.iter().filter(|model| query.provider.as_ref().is_none_or(|provider| *provider == model.provider) && (needle.is_empty() || contains(model))).collect()
}

/// 全部内容近万条：没有条件时只列出最新发布的一批，搜索或筛选时匹配全部
pub fn page(models: &[Model], query: &CatalogQuery, saved: &CatalogConfig) -> CatalogPage {
    let selection = Selection::new(query.draft.as_ref().unwrap_or(saved), models);
    let (effective, found) = (selection.effective(), matching(models, query));
    let limit = match (query.purpose, query.provider.is_some() || !query.text.trim().is_empty()) {
        (CatalogPurpose::Import, false) => 50,
        (CatalogPurpose::Import, true) => 200,
        (CatalogPurpose::Select, false) => 80,
        (CatalogPurpose::Select, true) => 300,
    };
    let common: HashSet<&String> = selection.common.iter().map(|(key, _)| key).collect();
    CatalogPage {
        total: found.len() as u32,
        entries: found
            .into_iter()
            .take(limit)
            .map(|model| CatalogEntry {
                key: model.key.clone(),
                provider: model.provider_name.clone(),
                id: model.normalized.clone(),
                model: model.id.clone(),
                name: model.name.clone(),
                released: model.released.clone(),
                input: price(model.input),
                output: price(model.output),
                cache_read: model.cache_read.map(price),
                cache_write: model.cache_write.map(price),
                common: common.contains(&model.key),
                synced: effective.contains(&model.key),
            })
            .collect(),
        providers: providers(models),
        selected: effective.len() as u32,
        common: selection.common.len() as u32,
    }
}

/// 出现过的供应商，按名称排列
pub fn providers(models: &[Model]) -> Vec<Choice> {
    let mut seen = HashSet::new();
    let mut list: Vec<&Model> = models.iter().filter(|model| seen.insert(&model.provider)).collect();
    list.sort_by(|a, b| by_name(&a.provider_name, &b.provider_name));
    list.into_iter().map(|model| Choice { value: model.provider.clone(), title: model.provider_name.clone() }).collect()
}

/// 勾选一个、全选或清空筛选结果，返回新的勾选
pub fn pick(models: &[Model], mut draft: CatalogConfig, pick: &CatalogPick) -> CatalogConfig {
    let mut selection = Selection::new(&draft, models);
    let keys = |query: &CatalogQuery| matching(models, query).into_iter().map(|model| model.key.as_str()).collect::<Vec<_>>();
    match pick {
        CatalogPick::Toggle { key } => selection.toggle(key),
        CatalogPick::All { query } => selection.select(keys(query)),
        CatalogPick::None { query } => selection.deselect(keys(query)),
    }
    selection.apply(&mut draft);
    draft
}

// ───────────── 同步 ─────────────

/// 自动同步的最短间隔
const INTERVAL: Millis = 6 * 3_600_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// 未到时间、已关闭或目录已更换，没有写入
    pub skipped: bool,
    /// 写入的模型数
    pub imported: u32,
    /// 价格有变化的模型数
    pub changed: u32,
    pub synced_at: Option<Millis>,
}

/// 从公开目录更新模型价格。force 为真表示用户手动同步：不检查开关与间隔。会阻塞
pub fn sync(client: &Client, get: &Fetch, now: impl Fn() -> Millis, force: bool) -> Result<Outcome, String> {
    let skip = |synced_at: Option<Millis>| Ok(Outcome { skipped: true, synced_at, ..Default::default() });
    let initial = client.sync_state()?.config;
    let source = initial.source;
    if !force && (!initial.auto_sync_enabled || initial.last_sync_at.is_some_and(|at| now() - at < INTERVAL)) {
        return skip(initial.last_sync_at);
    }
    let attempt = || {
        let models = fetch(source, get)?;
        // 下载期间设置可能已改变，以最新的为准
        let latest = client.sync_state()?.config;
        if latest.source != source || !force && !latest.auto_sync_enabled {
            return skip(latest.last_sync_at);
        }
        let prices = resolve(client, &chosen(&models, &latest, source))?;
        let synced_at = now();
        let Some(changed) = client.record_sync(source, force, json!({ "status": "success", "syncedAt": synced_at, "entries": prices }))? else { return skip(None) };
        Ok(Outcome { skipped: false, imported: prices.len() as u32, changed, synced_at: Some(synced_at) })
    };
    attempt().or_else(|reason: String| {
        if let Ok(latest) = client.sync_state() {
            if latest.config.source != source {
                return skip(latest.config.last_sync_at);
            }
        }
        // 错误信息未能保存时，仍以原先的错误为准
        match client.record_sync(source, force, json!({ "status": "failure", "error": reason })) {
            Ok(None) => skip(None),
            _ => Err(reason),
        }
    })
}

/// 演示所用的目录：取自演示数据中的一页
pub fn demo() -> Vec<Model> {
    let number = |text: &String| text.parse().unwrap_or(0.0);
    let page = crate::demo::catalog_page();
    let model = |entry: CatalogEntry| Model {
        provider: entry.key.split('/').next().unwrap_or_default().into(),
        key: entry.key,
        provider_name: entry.provider,
        id: entry.model,
        normalized: entry.id,
        name: entry.name,
        released: entry.released,
        input: number(&entry.input),
        output: number(&entry.output),
        cache_read: entry.cache_read.as_ref().map(number),
        cache_write: entry.cache_write.as_ref().map(number),
    };
    sorted(page.entries.into_iter().map(model).collect())
}
