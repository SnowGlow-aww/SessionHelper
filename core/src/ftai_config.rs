//! FtAi 的数据位置与会话格式。

use std::ops::RangeInclusive;
use std::path::PathBuf;

use crate::config::get_home_dir;

/// 能够解读的会话格式版本。FtAi 只写 v4，并已冻结；更新的版本须先核对各种记录的含义，再放宽
pub(crate) const VERSIONS: RangeInclusive<u32> = 4..=4;

/// 数据目录：先看 `FTAI_HOST_HOME`，默认 `~/.ftai/harness`
pub(crate) fn data_dir() -> PathBuf {
    std::env::var_os("FTAI_HOST_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| get_home_dir().join(".ftai").join("harness"))
}

/// 模型的名称，略去其前的路由：`gateway/openai/gpt-6.3-astra` 与 `auto/gpt-6.3-astra` 是同一个模型
pub(crate) fn bare_model(model: &str) -> &str {
    model.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(model)
}

#[cfg(test)]
mod tests {
    use super::bare_model;

    #[test]
    fn routes_are_left_out() {
        for (model, bare) in [
            ("gateway/openai/gpt-6.3-astra", "gpt-6.3-astra"),
            ("auto/gpt-6.3-astra", "gpt-6.3-astra"),
            ("deepseek-flash", "deepseek-flash"),
            ("vendor/", "vendor/"),
        ] {
            assert_eq!(bare_model(model), bare);
        }
    }
}
