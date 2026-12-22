//! 用量：核心库的调用、统计、汇率、价格目录与 CC Switch 导入。移植自原版 `Sources/Usage/`，由“usage”部分实现，见 DESIGN.md 第 8.8 节。

pub mod axis;
pub mod buckets;
pub mod catalog;
pub mod cc_switch;
pub mod client;
pub mod demo;
pub mod format;
pub mod model;
pub mod pricing;
pub mod rates;
pub mod region;
pub mod store;
pub mod web;

pub use store::{Today, Usage};

#[cfg(test)]
mod tests;
