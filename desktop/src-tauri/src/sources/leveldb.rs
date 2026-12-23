//! LevelDB 文件的最小读取：只找出键为 react-query-cache 的最新一项。格式有误之处一律略过，不会越界。

/// value 为 `None` 表示已删除
#[derive(Clone, Debug)]
pub struct Item {
    pub sequence: u64,
    pub database: u8,
    pub value: Option<Vec<u8>>,
}

/// 依次读取；内容不足时为 `None`
#[derive(Clone, Copy)]
pub struct Cursor<'a>(pub &'a [u8]);

impl<'a> Cursor<'a> {
    pub fn byte(&mut self) -> Option<u8> {
        let (byte, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*byte)
    }

    pub fn take(&mut self, count: u64) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(usize::try_from(count).ok()?)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn varint(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..63).step_by(7) {
            let next = self.byte()?;
            value |= u64::from(next & 0x7F) << shift;
            if next < 0x80 {
                return Some(value);
            }
        }
        None
    }

    pub fn little(&mut self, count: usize) -> Option<u64> {
        Some(self.take(count as u64)?.iter().rev().fold(0, |value, byte| value << 8 | u64::from(*byte)))
    }

    /// V8 的文字：`"` 为单字节，`c` 为 UTF-16；其前可能有补齐用的零
    pub fn text(&mut self) -> Option<String> {
        let start = self.0.iter().position(|byte| *byte != 0).unwrap_or(self.0.len());
        self.0 = &self.0[start..];
        let wide = match self.0.first()? {
            b'"' => false,
            b'c' => true,
            _ => return None,
        };
        self.0 = &self.0[1..];
        let count = self.varint()?;
        let bytes = self.take(count)?;
        Some(if wide {
            String::from_utf16_lossy(&bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect::<Vec<_>>())
        } else {
            bytes.iter().map(|byte| char::from(*byte)).collect()
        })
    }

    /// 文字，或真、假、空一类没有内容的值；其他类型为 `None`
    pub fn scalar(&mut self) -> Option<String> {
        if let Some(text) = self.text() {
            return Some(text);
        }
        if !b"TF0_".contains(self.0.first()?) {
            return None;
        }
        self.0 = &self.0[1..];
        Some(String::new())
    }
}

/// 对象仓库中的数据项：前缀为库、仓库、索引（1 为数据本身），其后为 UTF-16BE 的键
fn database(key: &[u8]) -> Option<u8> {
    const NAME: &str = "react-query-cache";
    let [0, database, _, 1, 1, length, name @ ..] = key else { return None };
    let same = usize::from(*length) == NAME.len() && name.len() == NAME.len() * 2 && name.chunks_exact(2).zip(NAME.bytes()).all(|(pair, byte)| pair == [0, byte]);
    same.then_some(*database)
}

const BLOCK: usize = 32_768;

/// 日志：每 32 KB 一块，块内为带类型的片段（1 完整，2、3、4 为首、中、尾），拼成一批写入
pub fn log(bytes: &[u8]) -> Option<Item> {
    let mut best = None;
    let mut batch: Option<Vec<u8>> = None;
    for block in bytes.chunks(BLOCK) {
        let mut cursor = Cursor(block);
        // 块末不足以写下片段头时补零
        while cursor.0.len() >= 7 {
            let Some((kind, part)) = piece(&mut cursor) else {
                batch = None;
                break;
            };
            if kind <= 2 {
                batch = Some(vec![]);
            }
            // 缺少开头的片段不完整，略过
            if let Some(batch) = &mut batch {
                batch.extend_from_slice(part);
            }
            if kind == 1 || kind == 4 {
                if let Some(batch) = batch.take() {
                    apply(&batch, &mut best);
                }
            }
        }
    }
    best
}

fn piece<'a>(cursor: &mut Cursor<'a>) -> Option<(u8, &'a [u8])> {
    cursor.take(4)?;
    let length = cursor.little(2)?;
    let kind = cursor.byte().filter(|kind| (1..=4).contains(kind))?;
    Some((kind, cursor.take(length)?))
}

/// 一批写入：起始的序号、项数，以及各项
fn apply(batch: &[u8], best: &mut Option<Item>) -> Option<()> {
    let mut cursor = Cursor(batch);
    let (first, count) = (cursor.little(8)?, cursor.little(4)?);
    for index in 0..count {
        // 0 为删除，1 为写入
        let kind = cursor.byte().filter(|kind| *kind < 2)?;
        let length = cursor.varint()?;
        let key = cursor.take(length)?;
        let value = if kind == 1 {
            let size = cursor.varint()?;
            Some(cursor.take(size)?)
        } else {
            None
        };
        if let Some(database) = database(key) {
            keep(best, first.wrapping_add(index), database, value);
        }
    }
    Some(())
}

fn keep(best: &mut Option<Item>, sequence: u64, database: u8, value: Option<&[u8]>) {
    if best.as_ref().is_none_or(|best| sequence >= best.sequence) {
        *best = Some(Item { sequence, database, value: value.map(<[u8]>::to_vec) });
    }
}

const MAGIC: [u8; 8] = [0x57, 0xFB, 0x80, 0x8B, 0x24, 0x75, 0x47, 0xDB];

/// 表：文件末尾指出索引所在，索引逐一指向数据块；键只写出与前一个不同的部分
pub fn table(bytes: &[u8]) -> Option<Item> {
    let (_, footer) = bytes.split_at_checked(bytes.len().checked_sub(48)?)?;
    let mut cursor = Cursor(footer.strip_suffix(&MAGIC)?);
    // 前两个数指向元数据的索引，用不到
    let (_, _, at, size) = (cursor.varint()?, cursor.varint()?, cursor.varint()?, cursor.varint()?);
    let mut best = None;
    each(&block(bytes, at, size)?, |_, handle| {
        let mut cursor = Cursor(handle);
        let (Some(at), Some(size)) = (cursor.varint(), cursor.varint()) else { return };
        let Some(data) = block(bytes, at, size) else { return };
        each(&data, |key, value| {
            // 键的末尾八字节为序号与类型，类型 0 为删除
            let Some((key, tail)) = key.split_last_chunk::<8>() else { return };
            if let Some(database) = database(key) {
                let tail = u64::from_le_bytes(*tail);
                keep(&mut best, tail >> 8, database, (tail & 0xFF == 1).then_some(value));
            }
        });
    });
    best
}

/// 一块内容，其后一字节为压缩方式
fn block(bytes: &[u8], at: u64, size: u64) -> Option<Vec<u8>> {
    let (start, size) = (usize::try_from(at).ok()?, usize::try_from(size).ok()?);
    let end = start.checked_add(size).filter(|end| *end < bytes.len())?;
    match bytes[end] {
        0 => Some(bytes[start..end].to_vec()),
        1 => snappy(&bytes[start..end]),
        _ => None,
    }
}

fn each(block: &[u8], mut work: impl FnMut(&[u8], &[u8])) -> Option<()> {
    let (body, tail) = block.split_last_chunk::<4>()?;
    let restarts = usize::try_from(u32::from_le_bytes(*tail)).ok()?.checked_mul(4)?;
    let mut cursor = Cursor(&body[..body.len().checked_sub(restarts)?]);
    let mut key: Vec<u8> = vec![];
    while !cursor.0.is_empty() {
        let (shared, added, size) = (cursor.varint()?, cursor.varint()?, cursor.varint()?);
        let shared = usize::try_from(shared).ok().filter(|shared| *shared <= key.len())?;
        let (suffix, value) = (cursor.take(added)?, cursor.take(size)?);
        key.truncate(shared);
        key.extend_from_slice(suffix);
        work(&key, value);
    }
    Some(())
}

pub fn snappy(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut cursor = Cursor(bytes);
    let size = usize::try_from(cursor.varint()?).ok().filter(|size| *size <= 64 << 20)?;
    let mut out: Vec<u8> = Vec::with_capacity(size);
    while let Some(tag) = cursor.byte() {
        let mut count = usize::from(tag >> 2) + 1;
        let back = match tag & 3 {
            0 => {
                if count > 60 {
                    count = usize::try_from(cursor.little(count - 60)?).ok()?.checked_add(1)?;
                }
                if count > size - out.len() {
                    return None;
                }
                out.extend_from_slice(cursor.take(count as u64)?);
                continue;
            }
            1 => {
                count = usize::from(tag >> 2 & 7) + 4;
                usize::from(tag >> 5) << 8 | usize::from(cursor.byte()?)
            }
            kind => usize::try_from(cursor.little(if kind == 2 { 2 } else { 4 })?).ok()?,
        };
        if back == 0 || back > out.len() || count > size - out.len() {
            return None;
        }
        // 距离可以小于长度，须逐个复制
        for _ in 0..count {
            out.push(out[out.len() - back]);
        }
    }
    (out.len() == size).then_some(out)
}
