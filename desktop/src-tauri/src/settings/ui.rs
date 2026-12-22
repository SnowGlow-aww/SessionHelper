use crate::context::Reply;
use crate::contract::*;
use crate::files;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 界面记住的选择，存于 `ui.json`。不随设置导出，读不出的项采用默认值。
pub struct UiStore {
    path: Option<PathBuf>,
    state: Mutex<UiState>,
}

const SIZES: [u32; 4] = [20, 50, 100, 200];

pub fn defaults() -> UiState {
    use RequestColumn::*;
    UiState {
        panel_page: PanelPage::Sessions,
        window_page: MainPage::Usage,
        performance_order: PerformanceOrder::Cpu,
        usage_range: UsageRange::Week,
        usage_metric: UsageMetric::Tokens,
        panel_range: UsageRange::Today,
        panel_metric: UsageMetric::Tokens,
        more_metrics: false,
        listing: UsageListing::Models,
        request_columns: vec![Time, App, Model, Effort, Cost, Input, Output, CacheRead, Speed, FirstToken],
        request_page_size: SIZES[0],
    }
}

impl UiStore {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("ui.json");
        let mut state = defaults();
        for (key, value) in files::object(&path).into_iter().flatten() {
            // 逐项读取，一项无法识别时不影响其他
            let one: Map<String, Value> = [(key, value)].into_iter().collect();
            if let Ok(patch) = serde_json::from_value(Value::Object(one)) {
                apply(&mut state, patch);
            }
        }
        UiStore { path: Some(path), state: Mutex::new(state) }
    }

    pub fn memory() -> Self {
        UiStore { path: None, state: Mutex::new(defaults()) }
    }

    pub fn get(&self) -> UiState {
        self.state.lock().unwrap().clone()
    }

    pub fn set(&self, patch: UiPatch) -> Reply<()> {
        let mut state = self.state.lock().unwrap();
        let before = state.clone();
        apply(&mut state, patch);
        match &self.path {
            Some(path) if *state != before => Ok(files::replace(path, format!("{:#}\n", json!(*state)).as_bytes())?),
            _ => Ok(()),
        }
    }
}

/// 不合规则的值略去：自定义的时间范围不保存，面板不提供单次耗时
fn apply(state: &mut UiState, patch: UiPatch) {
    fn set<T>(value: &mut T, next: Option<T>, accepts: impl Fn(&T) -> bool) {
        if let Some(next) = next.filter(accepts) {
            *value = next;
        }
    }
    let preset = |range: &UsageRange| !matches!(range, UsageRange::Custom { .. });
    set(&mut state.panel_page, patch.panel_page, |_| true);
    set(&mut state.window_page, patch.window_page, |_| true);
    set(&mut state.performance_order, patch.performance_order, |_| true);
    set(&mut state.usage_range, patch.usage_range, preset);
    set(&mut state.usage_metric, patch.usage_metric, |_| true);
    set(&mut state.panel_range, patch.panel_range, preset);
    set(&mut state.panel_metric, patch.panel_metric, |metric| *metric != UsageMetric::Duration);
    set(&mut state.more_metrics, patch.more_metrics, |_| true);
    set(&mut state.listing, patch.listing, |_| true);
    set(&mut state.request_columns, patch.request_columns, |columns| {
        let mut seen = std::collections::HashSet::new();
        !columns.is_empty() && columns.iter().all(|column| seen.insert(*column))
    });
    set(&mut state.request_page_size, patch.request_page_size, |size| SIZES.contains(size));
}
