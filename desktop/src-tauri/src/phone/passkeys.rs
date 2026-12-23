//! 通行密钥（WebAuthn）的登记与登录核验。移植自原版 `Passkeys.swift`。
//!
//! 只接受 ES256，手机与各家密码管理器均支持；不要求也不检查设备的出厂证明。

use super::vault;
use crate::t;
use ring::digest::{digest, SHA256};
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Credential {
    #[serde(with = "vault::bytes")]
    pub id: Vec<u8>,
    /// P-256 公钥的两个坐标，64 字节
    #[serde(with = "vault::bytes")]
    pub key: Vec<u8>,
    pub counter: u32,
    /// 已由系统同步到其他设备
    pub synced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Malformed,
    Challenge,
    Origin,
    RelyingParty,
    NotVerified,
    Algorithm,
    Signature,
    Counter,
}

impl Problem {
    pub fn text(self) -> String {
        match self {
            Problem::Malformed => t!("通行密钥的数据无效"),
            Problem::Challenge => t!("本次请求已过期，请重试"),
            Problem::Origin => t!("网址与本机不符"),
            Problem::RelyingParty => t!("通行密钥不属于本机"),
            Problem::NotVerified => t!("未通过面容、指纹或密码验证"),
            Problem::Algorithm => t!("不支持此通行密钥的类型"),
            Problem::Signature => t!("通行密钥的签名无效"),
            Problem::Counter => t!("通行密钥可能已被复制，已拒绝登录"),
        }
    }
}

/// 核对的依据：签发的随机数、网页的来源与本机名称
#[derive(Clone, Copy)]
pub struct Expected<'a> {
    pub challenge: &'a [u8],
    pub origin: &'a str,
    pub host: &'a str,
}

/// 登记：核对来源与随机数后，取出公钥
pub fn register(client_data: &[u8], attestation: &[u8], expected: Expected) -> Result<Credential, Problem> {
    check(client_data, "webauthn.create", expected)?;
    let Some(Value::Map(object)) = Reader::new(attestation).read(0) else { return Err(Problem::Malformed) };
    let Some(Value::Bytes(raw)) = object.get(&Value::Text("authData".into())) else { return Err(Problem::Malformed) };
    Authenticator::parse(raw, expected.host)?.attested.ok_or(Problem::Malformed)
}

/// 登录：返回更新后的计数
pub fn verify(credential: &Credential, client_data: &[u8], authenticator_data: &[u8], signature: &[u8], expected: Expected) -> Result<u32, Problem> {
    check(client_data, "webauthn.get", expected)?;
    let data = Authenticator::parse(authenticator_data, expected.host)?;
    let signed = [authenticator_data, digest(&SHA256, client_data).as_ref()].concat();
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point(&credential.key)).verify(&signed, signature).map_err(|_| Problem::Signature)?;
    // 同步的通行密钥计数恒为零；否则每次使用必须增加
    if (data.counter, credential.counter) == (0, 0) || data.counter > credential.counter { Ok(data.counter) } else { Err(Problem::Counter) }
}

/// 未压缩的写法：0x04 后接两个坐标
fn point(key: &[u8]) -> Vec<u8> {
    [&[4], key].concat()
}

fn check(client_data: &[u8], kind: &str, expected: Expected) -> Result<(), Problem> {
    let object: Map<String, Json> = serde_json::from_slice(client_data).map_err(|_| Problem::Malformed)?;
    let text = |key: &str| object.get(key).and_then(Json::as_str);
    if text("type") != Some(kind) {
        return Err(Problem::Malformed);
    }
    if text("challenge").and_then(vault::decode).as_deref() != Some(expected.challenge) {
        return Err(Problem::Challenge);
    }
    if text("origin") != Some(expected.origin) || object.get("crossOrigin").and_then(Json::as_bool) == Some(true) {
        return Err(Problem::Origin);
    }
    Ok(())
}

/// 验证器数据：所属主机、标志、计数，登记时另含公钥
struct Authenticator {
    counter: u32,
    attested: Option<Credential>,
}

impl Authenticator {
    fn parse(bytes: &[u8], host: &str) -> Result<Self, Problem> {
        if bytes.len() < 37 {
            return Err(Problem::Malformed);
        }
        if bytes[..32] != *digest(&SHA256, host.as_bytes()).as_ref() {
            return Err(Problem::RelyingParty);
        }
        let flags = bytes[32];
        // 须有人在场（0x01）并已验证身份（0x04）
        if flags & 0x05 != 0x05 {
            return Err(Problem::NotVerified);
        }
        let counter = number(&bytes[33..37]) as u32;
        if flags & 0x40 == 0 {
            return Ok(Authenticator { counter, attested: None });
        }
        if bytes.len() < 55 {
            return Err(Problem::Malformed);
        }
        let length = number(&bytes[53..55]) as usize;
        if !(1..=1023).contains(&length) || bytes.len() <= 55 + length {
            return Err(Problem::Malformed);
        }
        let (id, rest) = bytes[55..].split_at(length);
        let Some(Value::Map(key)) = Reader::new(rest).read(0) else { return Err(Problem::Malformed) };
        let at = |label: i64| key.get(&Value::Integer(label));
        let (Some(Value::Integer(2)), Some(Value::Integer(-7)), Some(Value::Integer(1))) = (at(1), at(3), at(-1)) else { return Err(Problem::Algorithm) };
        let (Some(Value::Bytes(x)), Some(Value::Bytes(y))) = (at(-2), at(-3)) else { return Err(Problem::Algorithm) };
        let key = [x.as_slice(), y].concat();
        if x.len() != 32 || y.len() != 32 || !on_curve(&point(&key)) {
            return Err(Problem::Algorithm);
        }
        Ok(Authenticator { counter, attested: Some(Credential { id: id.to_vec(), key, counter, synced: flags & 0x10 != 0 }) })
    }
}

/// 是否为 P-256 曲线上的点（未压缩，65 字节）。ring 只在使用公钥时核对，因此以一次性的私钥试算
pub fn on_curve(point: &[u8]) -> bool {
    use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
    let own = EphemeralPrivateKey::generate(&ECDH_P256, &ring::rand::SystemRandom::new());
    own.is_ok_and(|own| agree_ephemeral(own, &UnparsedPublicKey::new(&ECDH_P256, point), |_| ()).is_ok())
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |value, byte| value << 8 | u64::from(*byte))
}

/// CBOR 的值，仅含通行密钥用到的类型
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Integer(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Value>),
    Map(BTreeMap<Value, Value>),
    Simple(u8),
}

/// CBOR 的读取。数据来自网络，长度与嵌套深度都须核对；残缺、过长、键重复的为 `None`
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader(data)
    }

    pub fn read(&mut self, depth: u32) -> Option<Value> {
        if depth >= 8 {
            return None;
        }
        let head = self.take(1)?[0];
        let argument = self.length(head & 0x1f)?;
        Some(match head >> 5 {
            0 => Value::Integer(argument as i64),
            1 => Value::Integer(-1 - argument as i64),
            2 => Value::Bytes(self.take(argument)?.to_vec()),
            3 => Value::Text(std::str::from_utf8(self.take(argument)?).ok()?.into()),
            // 每个元素至少占一个字节
            4 if argument <= self.0.len() => Value::Array((0..argument).map(|_| self.read(depth + 1)).collect::<Option<_>>()?),
            5 if argument <= self.0.len() => {
                let mut map = BTreeMap::new();
                for _ in 0..argument {
                    let key = self.read(depth + 1)?;
                    if map.insert(key, self.read(depth + 1)?).is_some() {
                        return None;
                    }
                }
                Value::Map(map)
            }
            7 => Value::Simple(head & 0x1f),
            _ => return None,
        })
    }

    fn length(&mut self, info: u8) -> Option<usize> {
        match info {
            0..24 => Some(info.into()),
            24..=27 => Some(number(self.take(1 << (info - 24))?)).filter(|value| *value <= i32::MAX as u64).map(|value| value as usize),
            _ => None,
        }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }
}
