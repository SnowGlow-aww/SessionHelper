//! 窗口的大小与位置：只有计算，不接触窗口。

use crate::contract::{Panel, PanelPage};
use crate::sys::Area;

/// 面板与图标、屏幕边缘的间隔（CSS 像素）
pub const GAP: f64 = 8.0;
/// 面板的最小高度
const SHORTEST: u32 = 80;

/// 显示器的工作区（物理像素，不含任务栏）与缩放
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub work: Area,
    pub scale: f64,
}

impl Screen {
    /// 工作区的大小（CSS 像素）
    fn size(&self) -> (f64, f64) {
        (self.work.width / self.scale, self.work.height / self.scale)
    }
}

/// 面板的宽度：不小于字号所需，不超出屏幕。与原版 `Layout.minimumWidth` 相同
pub fn panel_width(options: &Panel, screen: Option<&Screen>) -> u32 {
    let needed = (340.0 * f64::from(options.fonts.body) / 13.0 + 100.0).ceil();
    let limit = screen.map_or(f64::MAX, |screen| screen.size().0 - 2.0 * GAP);
    f64::from(options.width).max(needed).min(limit) as u32
}

/// 面板的最大高度
pub fn panel_limit(screen: Option<&Screen>) -> u32 {
    screen.map_or(900, |screen| (screen.size().1 - 2.0 * GAP).max(f64::from(SHORTEST)) as u32)
}

pub fn panel_height(wanted: u32, limit: u32) -> u32 {
    wanted.clamp(SHORTEST, limit.max(SHORTEST))
}

/// 打开时应显示的页：指定的，其次为设置中的；已从面板移除的不算。`None` 为上次所在的页
pub fn panel_page(options: &Panel, wanted: Option<PanelPage>) -> Option<PanelPage> {
    [wanted, options.opening_page].into_iter().flatten().find(|page| options.pages.contains(page))
}

/// 面板的左上角（物理像素）。size 为面板的大小（CSS 像素）。
/// 右缘与图标对齐，置于其上方；放不下时置于其下方；任务栏在屏幕左右两侧时，下缘与图标对齐。没有图标的位置时为工作区的右下角。始终留在工作区之内
pub fn panel_origin(near: Option<Area>, size: (u32, u32), screen: &Screen) -> (f64, f64) {
    let Screen { work, scale } = *screen;
    let (width, height, gap) = (f64::from(size.0) * scale, f64::from(size.1) * scale, GAP * scale);
    let (right, bottom) = (work.x + work.width, work.y + work.height);
    let (x, y) = match near {
        None => (right, bottom),
        Some(icon) => {
            let middle = icon.x + icon.width / 2.0;
            let above = icon.y - gap - height;
            let y = if middle < work.x || middle > right {
                icon.y + icon.height - height
            } else if above >= work.y {
                above
            } else {
                icon.y + icon.height + gap
            };
            (icon.x + icon.width - width, y)
        }
    };
    // 先限制右下，再限制左上：面板比工作区还大时，露出其开头
    ((x.min(right - gap - width)).max(work.x + gap).round(), (y.min(bottom - gap - height)).max(work.y + gap).round())
}

/// 主窗口的默认大小与最小大小（CSS 像素），均不超出屏幕
pub fn main_size(screen: Option<&Screen>) -> ((f64, f64), (f64, f64)) {
    let (width, height) = screen.map_or((1440.0, 860.0), Screen::size);
    let fit = |w: f64, h: f64| (w.min(width - 40.0).max(320.0), h.min(height - 40.0).max(240.0));
    (fit(1240.0, 880.0), fit(900.0, 560.0))
}

/// 记住的位置是否仍然可用：标题栏须有一段在某个屏幕之内，否则无法拖动
pub fn reachable(window: Area, screens: &[Screen]) -> bool {
    screens.iter().any(|screen| {
        let work = screen.work;
        let shown = (window.x + window.width).min(work.x + work.width) - window.x.max(work.x);
        shown >= 100.0 * screen.scale && window.y >= work.y - 1.0 && window.y + 30.0 * screen.scale <= work.y + work.height
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
        Area { x, y, width, height }
    }
    /// 1920×1080，任务栏在下方，高 48
    const BELOW: Screen = Screen { work: area(0.0, 0.0, 1920.0, 1032.0), scale: 1.0 };

    fn panel() -> Panel {
        crate::settings::defaults().panel
    }

    #[test]
    fn the_panel_sits_above_the_icon() {
        let icon = area(1700.0, 1040.0, 24.0, 24.0);
        assert_eq!(panel_origin(Some(icon), (560, 600), &BELOW), (1724.0 - 560.0, 1032.0 - 8.0 - 600.0), "不压住任务栏");
        // 靠近右缘时不超出屏幕
        assert_eq!(panel_origin(Some(area(1890.0, 1040.0, 24.0, 24.0)), (560, 600), &BELOW).0, 1920.0 - 8.0 - 560.0);
        assert_eq!(panel_origin(None, (560, 600), &BELOW), (1352.0, 424.0));
        // 隐藏的图标在弹出的小窗中，位于工作区之内
        assert_eq!(panel_origin(Some(area(1500.0, 900.0, 24.0, 24.0)), (560, 600), &BELOW), (964.0, 292.0));
    }

    #[test]
    fn taskbars_on_other_sides() {
        let top = Screen { work: area(0.0, 48.0, 1920.0, 1032.0), scale: 1.0 };
        assert_eq!(panel_origin(Some(area(1700.0, 12.0, 24.0, 24.0)), (560, 600), &top), (1164.0, 56.0), "置于其下方");
        let left = Screen { work: area(60.0, 0.0, 1860.0, 1080.0), scale: 1.0 };
        assert_eq!(panel_origin(Some(area(18.0, 900.0, 24.0, 24.0)), (560, 600), &left), (68.0, 324.0), "下缘与图标对齐");
        let right = Screen { work: area(0.0, 0.0, 1860.0, 1080.0), scale: 1.0 };
        assert_eq!(panel_origin(Some(area(1878.0, 900.0, 24.0, 24.0)), (560, 600), &right), (1292.0, 324.0));
    }

    /// 位于左侧、缩放 150% 的第二块屏幕
    #[test]
    fn other_screens_and_scales() {
        let screen = Screen { work: area(-2880.0, -200.0, 2880.0, 1548.0), scale: 1.5 };
        let (x, y) = panel_origin(Some(area(-300.0, 1360.0, 36.0, 36.0)), (560, 600), &screen);
        assert_eq!((x, y), (-264.0 - 840.0, 1348.0 - 12.0 - 900.0));
        assert_eq!((panel_limit(Some(&screen)), panel_limit(None)), (1016, 900));
        // 比工作区还大时露出开头
        assert_eq!(panel_origin(None, (4000, 4000), &screen), (-2868.0, -188.0));
    }

    #[test]
    fn sizes() {
        let mut options = panel();
        options.width = 420;
        options.fonts.body = 13;
        assert_eq!(panel_width(&options, None), 440, "不小于字号所需");
        options.fonts.body = 26;
        assert_eq!(panel_width(&options, None), 780);
        options.width = 1200;
        let small = Screen { work: area(0.0, 0.0, 1280.0, 720.0), scale: 1.25 };
        assert_eq!(panel_width(&options, Some(&small)), 1008);
        assert_eq!((panel_height(10, 900), panel_height(400, 900), panel_height(4000, 900), panel_height(400, 10)), (80, 400, 900, 80));
        assert_eq!(main_size(Some(&small)), ((984.0, 536.0), (900.0, 536.0)));
        assert_eq!(main_size(Some(&BELOW)), ((1240.0, 880.0), (900.0, 560.0)));
    }

    #[test]
    fn pages() {
        let mut options = panel();
        options.pages = vec![PanelPage::Sessions, PanelPage::Usage];
        options.opening_page = Some(PanelPage::Usage);
        assert_eq!(panel_page(&options, None), Some(PanelPage::Usage));
        assert_eq!(panel_page(&options, Some(PanelPage::Sessions)), Some(PanelPage::Sessions));
        assert_eq!(panel_page(&options, Some(PanelPage::Performance)), Some(PanelPage::Usage), "已移除的页不打开");
        options.opening_page = Some(PanelPage::Performance);
        assert_eq!(panel_page(&options, None), None);
    }

    #[test]
    fn remembered_positions() {
        let window = |x: f64, y: f64| area(x, y, 1240.0, 880.0);
        assert!(reachable(window(100.0, 100.0), &[BELOW]) && reachable(window(-1100.0, 0.0), &[BELOW]));
        assert!(!reachable(window(-1200.0, 0.0), &[BELOW]) && !reachable(window(2500.0, 100.0), &[BELOW]), "另一块屏幕已拔下");
        assert!(!reachable(window(100.0, -400.0), &[BELOW]) && !reachable(window(100.0, 1020.0), &[BELOW]));
    }
}
