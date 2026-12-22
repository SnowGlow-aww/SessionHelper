//! 价格的核对。移植自原版 `PricingRules.swift`。

use super::catalog;
use super::client::{ModelStats, Price};
use crate::context::Reply;
use crate::contract::{ErrorCode, ErrorInfo, PricingRow, UnpricedModel};
use crate::sources::model_name;
use crate::t;
use std::collections::HashSet;

/// 去掉两端的空白并核对。没有编号或名称、单价不是普通的非负小数时，返回可以直接显示的原因
pub fn checked(row: PricingRow) -> Reply<Price> {
    let trim = |text: String| text.trim().to_string();
    let price = Price {
        model_id: trim(row.id),
        display_name: trim(row.name),
        input_cost_per_million: trim(row.input),
        output_cost_per_million: trim(row.output),
        cache_read_cost_per_million: trim(row.cache_read),
        cache_creation_cost_per_million: trim(row.cache_write),
    };
    let numbers = [&price.input_cost_per_million, &price.output_cost_per_million, &price.cache_read_cost_per_million, &price.cache_creation_cost_per_million];
    let problem = if price.model_id.is_empty() {
        t!("请填写模型 ID")
    } else if price.display_name.is_empty() {
        t!("请填写显示名称")
    } else if !numbers.into_iter().all(|text| is_price(text)) {
        t!("价格必须为非负数")
    } else {
        return Ok(price);
    };
    Err(ErrorInfo::new(ErrorCode::Invalid, problem))
}

/// 核心库只接受普通写法的非负十进制数，不接受正负号与科学计数法
pub fn is_price(text: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match text.trim().split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(text.trim()),
    }
}

/// OpenCode 的免费渠道以 -free 结尾，费用本就为 0
pub fn is_free(model: &str) -> bool {
    catalog::normalized(model).ends_with("-free")
}

/// 有用量但没有价格的模型，用量多的在前。价格表中已有同名模型的不算：其价格为 0 是用户的设定
pub fn unpriced(models: Vec<ModelStats>, prices: &[Price]) -> Vec<UnpricedModel> {
    let known: HashSet<String> = prices.iter().map(|price| catalog::normalized(&price.model_id)).collect();
    let mut found: Vec<UnpricedModel> = models
        .into_iter()
        .filter(|item| {
            let id = catalog::normalized(&item.model);
            item.total_tokens > 0 && item.total_cost == 0.0 && !["", "unknown", "null", "none"].contains(&id.as_str()) && !known.contains(&id) && !is_free(&id)
        })
        .map(|item| UnpricedModel { name: model_name(Some(&item.model)), tokens: item.total_tokens, model: item.model })
        .collect();
    found.sort_by_key(|item| std::cmp::Reverse(item.tokens));
    found
}

impl From<Price> for PricingRow {
    fn from(price: Price) -> Self {
        PricingRow {
            id: price.model_id,
            name: price.display_name,
            input: price.input_cost_per_million,
            output: price.output_cost_per_million,
            cache_read: price.cache_read_cost_per_million,
            cache_write: price.cache_creation_cost_per_million,
        }
    }
}
