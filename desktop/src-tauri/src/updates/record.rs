//! 跨越重新启动的记录：数据文件夹中的 `update.json`。守护进程（[`super::guard`]）凭其中的 `pending` 得知新版本是否已经正常运行。

use super::manifest::Changes;
use crate::contract::Millis;
use crate::{files, t};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;

pub const NAME: &str = "update.json";

/// 更新未能进行的原因。以名称存盘，文字在显示时才取
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    Network,
    /// 清单不是预期的内容
    Feed,
    Proof,
    Address,
    /// 已收到一部分而没有收完
    Interrupted,
    /// 大小或 SHA-256 与清单不符
    Package,
    Contents,
    Signature,
    Disk,
    /// 程序所在的位置不可写，或系统不允许运行安装程序
    Place,
    /// 没有取得管理员权限，或系统的安装工具报错
    Denied,
    /// 安装程序没有换上新版本
    Installer,
    /// 新版本没有正常启动
    Launch,
    /// 同上，而原来的程序也没有能换回，暂以留下的一份运行
    Stranded,
    Busy,
    /// 下载期间有进程被暂停，须重新确认
    Paused,
}

impl Problem {
    pub fn text(self) -> String {
        match self {
            Problem::Network => t!("无法连接更新服务器"),
            Problem::Feed => t!("更新信息无法识别"),
            Problem::Proof => t!("更新信息未通过核对"),
            Problem::Address => t!("更新的地址不受信任"),
            Problem::Interrupted => t!("下载中断"),
            Problem::Package => t!("下载的文件与更新信息不符"),
            Problem::Contents => t!("安装包的内容不正确"),
            Problem::Signature => t!("安装包的签名不正确"),
            Problem::Disk => t!("无法写入磁盘"),
            Problem::Place => t!("系统不允许替换程序"),
            Problem::Denied => t!("没有取得管理员权限，或安装工具出错"),
            Problem::Installer => t!("安装程序没有完成，仍为原来的版本"),
            Problem::Launch => t!("新版本未能启动，已恢复原来的版本"),
            Problem::Stranded => t!("新版本未能启动，暂以原来的版本运行，请到下载页重新安装"),
            Problem::Busy => t!("正在备份或处理数据，请稍后再试"),
            Problem::Paused => t!("现有已暂停的进程，请再次点按“立即更新”"),
        }
    }

    /// 与安装包本身无关，稍后即可再试，不计入次数。下载中断的须计入：否则网络每次都在途中断开时，会不停地从头下载
    pub fn passes(self) -> bool {
        matches!(self, Problem::Network | Problem::Busy | Problem::Paused)
    }
}

/// 正在换上的版本。新版本运行片刻之后清除；其间没有清除的，由守护进程换回原来的版本
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    /// 由留下的一份换用重新安装的程序时为空：事先不知其版本
    pub version: String,
    /// 已知没有成功的原因。写明之后，守护进程不再等待，立即使原来的版本重新运行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    pub version: String,
    pub count: u32,
    pub at: Millis,
    pub problem: Problem,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub version: String,
    pub changes: Changes,
}

/// 检查得知的新版本。重新启动之后据此显示，安装之前仍须重新取得清单
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub version: String,
    /// 首次得知的时刻
    pub at: Millis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<Millis>,
    #[serde(default)]
    pub changes: Changes,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    /// 上次检查成功的时刻
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<Millis>,
    /// 上次检查所得，没有更高的版本时为空
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<Found>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<Pending>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// 最近一次由更新换上的版本与其更新内容；换上之前即已写下
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<Installed>,
    /// 刚更新到、尚未通知的版本
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// 已提醒过的版本
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announced: Option<String>,
    /// 已提醒过须到下载页取得的版本
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directed: Option<String>,
}

impl Record {
    /// 逐项读取：换回原来的版本后，读到的是较新的版本写下的，其中一项无法识别时，其余的仍须处理
    pub fn read(data: &Path) -> Self {
        Self::load(data).unwrap_or_default()
    }

    /// 文件不存在，或此刻读不到时为 `None`
    pub fn load(data: &Path) -> Option<Self> {
        let file = files::object(&data.join(NAME))?;
        fn item<T: serde::de::DeserializeOwned>(file: &Map<String, Value>, key: &str) -> Option<T> {
            file.get(key).and_then(|value| serde_json::from_value(value.clone()).ok())
        }
        Some(Record {
            last: item(&file, "last"),
            found: item(&file, "found"),
            pending: item(&file, "pending"),
            failure: item(&file, "failure"),
            installed: item(&file, "installed"),
            updated: item(&file, "updated"),
            announced: item(&file, "announced"),
            directed: item(&file, "directed"),
        })
    }

    pub fn write(&self, data: &Path) -> std::io::Result<()> {
        files::replace(&data.join(NAME), format!("{:#}\n", serde_json::to_value(self)?).as_bytes())
    }

    /// 某一版本已失败的次数
    pub fn failures(&self, version: &str) -> u32 {
        self.failure.as_ref().filter(|failure| failure.version == version).map_or(0, |failure| failure.count)
    }

    pub fn fail(&mut self, version: &str, problem: Problem, at: Millis) {
        self.failure = Some(Failure { version: version.into(), count: self.failures(version) + 1, at, problem });
    }
}
