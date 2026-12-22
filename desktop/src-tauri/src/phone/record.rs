//! `phone.json`：已添加的手机、登录、证书与推送的私钥。仅本用户可读，不随备份与设置导出。

use super::certificate::Certificate;
use super::passkeys::Credential;
use super::push::Subscription;
use super::vault::{self, Secret};
use crate::contract::Millis;
use crate::files;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    /// 登记时本机的名称；名称改变后，原有的通行密钥无法使用
    pub host: String,
    pub credential: Credential,
    pub added: Millis,
    pub last_used: Option<Millis>,
    /// 接收通知的订阅。通行密钥可能同步到数台设备，因此可有多个
    #[serde(default)]
    pub push: Vec<Subscription>,
}

/// 登录后的凭据只存摘要
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Login {
    pub digest: String,
    /// 手机的 id
    pub device: String,
    pub since: Millis,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Record {
    /// 本机在局域网中的名称，首次开启时生成
    pub host: Option<String>,
    /// 通行密钥中的用户标识，随机生成
    #[serde(with = "vault::bytes")]
    pub user: Vec<u8>,
    pub devices: Vec<Device>,
    pub logins: Vec<Login>,
    /// 按本机名称保存
    pub certificates: BTreeMap<String, Certificate>,
    /// 向推送服务表明身份的私钥，首次需要时生成
    pub vapid: Option<Secret>,
}

impl Default for Record {
    fn default() -> Self {
        Record { host: None, user: vault::random::<32>().to_vec(), devices: vec![], logins: vec![], certificates: BTreeMap::new(), vapid: None }
    }
}

impl Record {
    /// 逐项读取：某一项缺少或无法识别时，其余的仍然保留。文件无法识别，或证书的私钥解不开时，留下原件并返回真：手机须重新添加或重新信任证书
    pub fn load(path: &Path) -> (Self, bool) {
        let Some(mut found) = files::object(path) else {
            let damaged = path.exists();
            if damaged {
                files::set_aside(path);
            }
            return (Record::default(), damaged);
        };
        fn read<T: DeserializeOwned>(value: Option<serde_json::Value>) -> Option<T> {
            serde_json::from_value(value?).ok()
        }
        let mut record = Record::default();
        record.host = read(found.remove("host"));
        record.user = read::<String>(found.remove("user")).and_then(|user| vault::decode(&user)).unwrap_or(record.user);
        record.devices = read(found.remove("devices")).unwrap_or_default();
        record.logins = read(found.remove("logins")).unwrap_or_default();
        record.vapid = read(found.remove("vapid"));
        let mut damaged = false;
        for (host, value) in read::<BTreeMap<String, serde_json::Value>>(found.remove("certificates")).unwrap_or_default() {
            match serde_json::from_value(value) {
                Ok(certificate) => drop(record.certificates.insert(host, certificate)),
                Err(_) => damaged = true,
            }
        }
        if damaged {
            let mut name = path.file_name().unwrap_or_default().to_os_string();
            name.push(".damaged");
            let _ = std::fs::copy(path, path.with_file_name(name));
        }
        (record, damaged)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        files::replace(path, &serde_json::to_vec(self)?)?;
        vault::restrict(path);
        Ok(())
    }

    pub fn device(&mut self, id: &str) -> Option<&mut Device> {
        self.devices.iter_mut().find(|device| device.id == id)
    }

    /// 去掉符合条件的订阅
    pub fn unsubscribe(&mut self, matches: impl Fn(&Subscription) -> bool) {
        self.devices.iter_mut().for_each(|device| device.push.retain(|item| !matches(item)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_read_is_kept() {
        let folder = std::env::temp_dir().join(format!("sessions-helper-record-{}", uuid::Uuid::new_v4()));
        let path = folder.join("phone.json");
        assert_eq!(Record::load(&path).0.devices, [], "没有记录时从头开始");
        let host = "sessions-0001.local";
        let mut record = Record { host: Some(host.into()), vapid: Some(Secret(vec![7; 9])), ..Record::default() };
        record.certificates.insert(host.into(), Certificate::issue(host, crate::demo::now()).unwrap());
        record.save(&path).unwrap();
        assert_eq!(Record::load(&path), (record.clone(), false));
        // 缺少或不认识的项不影响其他
        let mut file = files::object(&path).unwrap();
        file.remove("user");
        file.insert("logins".into(), 5.into());
        file.insert("later".into(), true.into());
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let (partial, damaged) = Record::load(&path);
        assert!(!damaged && partial.certificates == record.certificates && partial.vapid == record.vapid && partial.user != record.user && partial.user.len() == 32);
        // 证书解不开：留下副本，其余照旧
        file["certificates"][host]["key"] = "@".into();
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let (locked, damaged) = Record::load(&path);
        assert!(damaged && locked.certificates.is_empty() && locked.host == record.host && path.exists() && path.with_file_name("phone.json.damaged").exists());
        // 写到一半的文件改名保留，不直接覆盖
        let whole = serde_json::to_vec(&record).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 5]).unwrap();
        assert!(Record::load(&path).1 && !path.exists());
        assert_eq!(std::fs::read(path.with_file_name("phone.json.damaged")).unwrap(), whole[..whole.len() - 5]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
