//! `phone.json` 中的二进制与私钥。二进制以 base64url 书写；私钥在 Windows 上另以 DPAPI 加密，只有同一用户能够解开。

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};

/// 随机字节，用于口令、登录凭据与盐
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // 系统的随机数取不到时，任何凭据都不可信
    SystemRandom::new().fill(&mut bytes).expect("系统无法提供随机数"); // 不译
    bytes
}

pub fn encode(data: &[u8]) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(data)
}

/// 末尾的 = 可有可无，与浏览器给出的相同
pub fn decode(text: &str) -> Option<Vec<u8>> {
    BASE64_URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

/// 用于 `#[serde(with = "vault::bytes")]`
pub mod bytes {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::encode(data))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        super::decode(&String::deserialize(d)?).ok_or_else(|| D::Error::custom("base64"))
    }
}

/// 私钥（PKCS #8）。不出现在调试输出中
#[derive(Clone, PartialEq)]
pub struct Secret(pub Vec<u8>);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret")
    }
}

impl serde::Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let sealed = system::seal(&self.0).ok_or_else(|| serde::ser::Error::custom("DPAPI"))?;
        s.serialize_str(&encode(&sealed))
    }
}

impl<'de> serde::Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        system::open(&bytes::deserialize(d)?).map(Secret).ok_or_else(|| serde::de::Error::custom("DPAPI"))
    }
}

pub use system::restrict;

#[cfg(not(windows))]
mod system {
    pub fn seal(data: &[u8]) -> Option<Vec<u8>> {
        Some(data.to_vec())
    }

    pub fn open(data: &[u8]) -> Option<Vec<u8>> {
        Some(data.to_vec())
    }

    /// 新建时权限即为 0600，见 `files::replace`
    pub fn restrict(_path: &std::path::Path) {}
}

#[cfg(windows)]
mod system {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{Result, HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    use windows::Win32::Security::{GetTokenInformation, SetFileSecurityW, TokenUser, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
    }

    /// 取出系统分配的内容并释放
    fn take(given: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: 由 CryptProtectData 或 CryptUnprotectData 分配，长度由其写明，只释放一次
        unsafe {
            let data = std::slice::from_raw_parts(given.pbData, given.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(given.pbData.cast())));
            data
        }
    }

    pub fn seal(data: &[u8]) -> Option<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: 两个结构在调用期间有效；不出现系统的界面
        unsafe { CryptProtectData(&blob(data), PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
        Some(take(out))
    }

    pub fn open(data: &[u8]) -> Option<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: 同上
        unsafe { CryptUnprotectData(&blob(data), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
        Some(take(out))
    }

    /// 只允许本用户与系统读写，不沿用上级文件夹的权限。失败时仍有上级文件夹（用户自己的 AppData）的限制
    pub fn restrict(path: &Path) {
        if let Err(error) = apply(path) {
            log::warn!("phone.json: {error}");
        }
    }

    fn apply(path: &Path) -> Result<()> {
        let rule = HSTRING::from(format!("D:P(A;;FA;;;SY)(A;;FA;;;{})", user()?));
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: 描述符由系统分配，用后释放一次；两个字符串以零结尾，在调用期间有效
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&rule, SDDL_REVISION_1, &mut descriptor, None)?;
            let result = SetFileSecurityW(PCWSTR(name.as_ptr()), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, descriptor).ok();
            LocalFree(Some(HLOCAL(descriptor.0)));
            result
        }
    }

    /// 当前用户的 SID
    fn user() -> Result<String> {
        // SAFETY: 令牌用后关闭；缓冲区按 u64 对齐且足够容纳 TOKEN_USER 与其后的 SID（至多 68 字节）
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            let (mut buffer, mut length) = ([0u64; 32], 0);
            let read = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), size_of_val(&buffer) as u32, &mut length);
            let _ = CloseHandle(token);
            read?;
            let mut text = PWSTR::null();
            ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
            let result = text.to_string();
            LocalFree(Some(HLOCAL(text.0.cast())));
            Ok(result?)
        }
    }

    #[cfg(test)]
    #[test]
    fn sealed_for_this_user() {
        let sealed = seal(b"secret").unwrap();
        assert!(sealed != b"secret" && open(&sealed).unwrap() == b"secret" && open(b"secret").is_none());
        let path = std::env::temp_dir().join(format!("sessions-helper-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, "x").unwrap();
        apply(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        assert_eq!(encode(&[0xfb, 0xff, 0]), "-_8A");
        assert_eq!(decode("-_8A"), decode("-_8A=="));
        assert!(decode("+/8A").is_none() && decode("a").is_none());
        let secret = Secret(vec![1, 2, 3]);
        let text = serde_json::to_string(&secret).unwrap();
        assert_eq!(serde_json::from_str::<Secret>(&text).unwrap(), secret);
        assert_eq!(format!("{secret:?}"), "Secret");
        assert_ne!(random::<16>(), random::<16>());
    }
}
