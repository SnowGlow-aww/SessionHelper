//! DSH 类格式的会话文件：DeepSeek Harness 与由它发展而来的工具，都把会话写成首尾相接、各自独立的 zstd 帧。
//! 读取会话的状态（[`crate::live`]）与导入用量（[`crate::services`]）共用；其中没有任何一种工具的差异。
//!
//! 帧的扫描移植自 cc-switch（MIT）的 src-tauri/src/services/session_usage_dsh.rs。

/// zstd 帧魔数（little-endian 字节序）。
pub(crate) const ZSTD_MAGIC: u32 = 0xFD2F_B528;

/// 由文件名得出格式的版本；不是会话日志的为 `None`。session.jsonl 为最早的格式，其后为 session.v1.jsonl、
/// session.v2.jsonl……，压缩后另有 .zstd；写到一半的另有后缀，不在其中
pub(crate) fn version(name: &str) -> Option<u32> {
    let rest = name.strip_suffix(".zstd").unwrap_or(name).strip_prefix("session.")?.strip_suffix("jsonl")?;
    if rest.is_empty() { Some(0) } else { rest.strip_prefix('v')?.strip_suffix('.')?.parse().ok() }
}

/// 按 zstd 帧结构扫描拼接流，返回完整帧的字节区间和可能存在的残缺尾帧起点。
///
/// 只做结构扫描、不解压：这样才能在不解码的情况下判断“最后一帧是否写完整”。
pub(crate) fn scan_zstd_frames(buffer: &[u8]) -> (Vec<(usize, usize)>, Option<usize>) {
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while offset < buffer.len() {
        let start = offset;
        if buffer.len() - offset < 4 {
            return (frames, Some(start));
        }
        let magic = u32::from_le_bytes([
            buffer[offset],
            buffer[offset + 1],
            buffer[offset + 2],
            buffer[offset + 3],
        ]);
        if magic != ZSTD_MAGIC {
            return (frames, Some(start));
        }
        offset += 4;
        if offset == buffer.len() {
            return (frames, Some(start));
        }
        let descriptor = buffer[offset];
        offset += 1;
        if descriptor & 0x18 != 0 {
            // 保留位非零：不是合法的帧头，当作残缺尾帧停下。
            return (frames, Some(start));
        }
        let content_size_flag = descriptor >> 6;
        let single_segment = descriptor & 0x20 != 0;
        let checksum = descriptor & 0x04 != 0;
        let dictionary_flag = descriptor & 0x03;
        let dictionary_bytes = if dictionary_flag == 3 {
            4
        } else {
            usize::from(dictionary_flag)
        };
        let content_size_bytes = if content_size_flag == 0 {
            if single_segment {
                1
            } else {
                0
            }
        } else {
            1usize << content_size_flag
        };
        let window_descriptor_bytes = if single_segment { 0 } else { 1 };
        let remaining = window_descriptor_bytes + dictionary_bytes + content_size_bytes;
        if buffer.len() - offset < remaining {
            return (frames, Some(start));
        }
        offset += remaining;

        loop {
            if buffer.len() - offset < 3 {
                return (frames, Some(start));
            }
            let header = u32::from(buffer[offset])
                | (u32::from(buffer[offset + 1]) << 8)
                | (u32::from(buffer[offset + 2]) << 16);
            offset += 3;
            let last_block = header & 1 != 0;
            let block_type = (header >> 1) & 0x03;
            let block_size = (header >> 3) as usize;
            if block_type == 0x03 {
                // 保留块类型：结构损坏，不再往后扫。
                return (frames, Some(start));
            }
            let payload_bytes = if block_type == 0x01 { 1 } else { block_size };
            if buffer.len() - offset < payload_bytes {
                return (frames, Some(start));
            }
            offset += payload_bytes;
            if last_block {
                break;
            }
        }
        if checksum {
            if buffer.len() - offset < 4 {
                return (frames, Some(start));
            }
            offset += 4;
        }
        frames.push((start, offset));
    }
    (frames, None)
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn versions_come_from_the_name() {
        for (name, expected) in [
            ("session.jsonl", Some(0)),
            ("session.v4.jsonl", Some(4)),
            ("session.v4.jsonl.zstd", Some(4)),
            ("session.v12.jsonl.zstd", Some(12)),
            ("session.v4.jsonl.zstd.0a1b.tmp", None),
            ("session.vx.jsonl", None),
            ("session.lock", None),
            ("other.v4.jsonl", None),
        ] {
            assert_eq!(version(name), expected, "{name}");
        }
    }
}
