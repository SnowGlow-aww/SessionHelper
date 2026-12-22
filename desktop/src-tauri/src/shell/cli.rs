//! 命令行。只处理一件事便退出的（`--json`、`--import-cc-switch`、`--add-phone`）在建立窗口之前执行。

use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// 演示：内容虚构，不读写数据，窗口不显示
    pub demo: bool,
    /// 开机启动：不显示窗口
    pub background: bool,
    /// 截图的文件夹，与场景清单
    pub shot: Option<PathBuf>,
    pub scenes: Option<PathBuf>,
}

impl Options {
    /// 不认识的一律略过：系统与桌面环境可能附加参数
    pub fn parse(arguments: impl Iterator<Item = String>) -> Self {
        let mut options = Options::default();
        let mut arguments = arguments.skip(1);
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--demo" => options.demo = true,
                "--background" => options.background = true,
                "--shot" => options.shot = arguments.next().map(PathBuf::from),
                "--scenes" => options.scenes = arguments.next().map(PathBuf::from),
                _ => {}
            }
        }
        options
    }
}

/// 只处理一件事便退出的命令，返回退出码；不是这样的命令时为 `None`
pub fn run(_arguments: &[String]) -> Option<i32> {
    None
}
