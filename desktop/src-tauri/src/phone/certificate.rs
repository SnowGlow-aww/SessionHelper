//! 只供本机名称使用的一套证书：一张以名称限制的根证书，与由它签发、前后衔接的五张服务器证书。各字段与原版 `DER.swift` 相同（测试逐项对照）。
//!
//! 根证书的私钥签发后即丢弃，且根证书限定只能用于该名称；手机信任它，不会使其他网站的证书受到影响。
//! 苹果系统要求服务器证书的有效期不超过 825 天。为免到期后须在手机上重新信任，一次签发数张，共约十年。

use super::vault::{self, Secret};
use crate::contract::{CertificateInfo, Millis};
use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY, SHA256};
use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyIdMethod, KeyPair, KeyUsagePurpose, NameConstraints, PublicKeyData, SanType,
    SerialNumber, PKCS_ECDSA_P256_SHA256,
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

const DAY: Millis = 86_400_000;
const COUNT: i64 = 5;
const LASTS: Millis = 800 * DAY;
const OVERLAP: Millis = 40 * DAY;

/// 存于 `phone.json`，以本机名称为键
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Certificate {
    /// 证书在手机的信任设置中显示的名称
    pub name: String,
    /// 根证书的 DER；其私钥签发后即丢弃
    #[serde(with = "vault::bytes")]
    pub root: Vec<u8>,
    pub leaves: Vec<Leaf>,
    /// 服务器证书的私钥（PKCS #8），各张共用
    pub key: Secret,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leaf {
    #[serde(with = "vault::bytes")]
    pub certificate: Vec<u8>,
    pub from: Millis,
    pub until: Millis,
}

impl Certificate {
    pub fn issue(host: &str, now: Millis) -> Result<Self, String> {
        Self::make(host, now).map_err(|error| error.to_string())
    }

    fn make(host: &str, now: Millis) -> Result<Self, rcgen::Error> {
        let (authority, server) = (KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?, KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?);
        let start = now - DAY;
        let end = start + COUNT * (LASTS - OVERLAP) + OVERLAP;
        let name = format!("Sessions Helper {host}");
        let mut root = params(&name, &authority, start, end);
        root.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        root.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        // 只允许此名称，不允许任何 IP 地址
        root.name_constraints = Some(NameConstraints {
            permitted_subtrees: vec![GeneralSubtree::DnsName(host.into())],
            excluded_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::V4([0; 4], [0; 4])), GeneralSubtree::IpAddress(CidrSubnet::V6([0; 16], [0; 16]))],
        });
        let certificate = root.self_signed(&authority)?;
        let issuer = Issuer::new(root, authority);
        let leaves = (0..COUNT).map(|index| {
            let from = start + index * (LASTS - OVERLAP);
            let until = (from + LASTS).min(end);
            let mut leaf = params(host, &server, from, until);
            leaf.is_ca = IsCa::ExplicitNoCa;
            leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            leaf.subject_alt_names = vec![SanType::DnsName(host.try_into()?)];
            leaf.use_authority_key_identifier_extension = true;
            Ok(Leaf { certificate: leaf.signed_by(&server, &issuer)?.der().to_vec(), from, until })
        });
        Ok(Certificate { name, root: certificate.der().to_vec(), leaves: leaves.collect::<Result<_, rcgen::Error>>()?, key: Secret(server.serialize_der()) })
    }

    /// 此时应使用的一张：已生效的之中最新的。全部到期时为 `None`，须重新签发
    pub fn leaf(&self, now: Millis) -> Option<&Leaf> {
        let begun = self.leaves.iter().rfind(|leaf| leaf.from + DAY <= now).or(self.leaves.first())?;
        Some(begun).filter(|leaf| leaf.until > now)
    }

    /// 名称与根证书的 SHA-256，后者供在手机上核对
    pub fn info(&self) -> CertificateInfo {
        let bytes: Vec<String> = digest(&SHA256, &self.root).as_ref().iter().map(|byte| format!("{byte:02X}")).collect();
        CertificateInfo { name: self.name.clone(), fingerprint: bytes.join(" ") }
    }

    /// TLS 1.2 以上，只用 HTTP/1.1
    pub fn tls(&self, leaf: &Leaf) -> Result<Arc<ServerConfig>, String> {
        #[allow(deprecated)] // 见 lib.rs
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let chain = vec![CertificateDer::from(leaf.certificate.clone())];
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|builder| builder.with_no_client_auth().with_single_cert(chain, PrivatePkcs8KeyDer::from(self.key.0.clone()).into()))
            .map_err(|error| error.to_string())?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
}

fn params(name: &str, key: &KeyPair, from: Millis, until: Millis) -> CertificateParams {
    let moment = |at: Millis| rcgen::date_time_ymd(1970, 1, 1) + Duration::from_secs((at / 1000).max(0) as u64);
    let mut result = CertificateParams::default();
    (result.not_before, result.not_after) = (moment(from), moment(until));
    result.distinguished_name = DistinguishedName::new();
    result.distinguished_name.push(DnType::CommonName, name);
    result.key_identifier_method = KeyIdMethod::PreSpecified(digest(&SHA1_FOR_LEGACY_USE_ONLY, key.der_bytes()).as_ref().to_vec());
    let mut serial = vault::random::<16>();
    serial[0] = serial[0] & 0x7f | 0x01;
    result.serial_number = Some(SerialNumber::from_slice(&serial));
    result
}
