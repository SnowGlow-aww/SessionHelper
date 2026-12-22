//! 读取数据库二进制字段中的 protobuf 内容，只取指定编号的字段，不需要完整的消息定义。
//! 遇到无法识别的内容即停止，此前读到的字段仍然有效。

use crate::contract::Millis;

#[derive(Clone, Copy)]
pub struct Message<'a>(pub &'a [u8]);

enum Field<'a> {
    Integer(u64),
    Bytes(&'a [u8]),
}

/// 以下各方法的 path 为逐级进入的字段编号
impl<'a> Message<'a> {
    pub fn message(self, path: &[u64]) -> Option<Self> {
        path.iter().try_fold(self, |message, field| match message.last(*field)? {
            Field::Bytes(inner) => Some(Message(inner)),
            Field::Integer(_) => None,
        })
    }

    pub fn integer(self, path: &[u64]) -> Option<i64> {
        match self.field(path)? {
            Field::Integer(value) => Some(value as i64),
            Field::Bytes(_) => None,
        }
    }

    pub fn string(self, path: &[u64]) -> Option<&'a str> {
        match self.field(path)? {
            Field::Bytes(value) => std::str::from_utf8(value).ok().filter(|text| !text.is_empty()),
            Field::Integer(_) => None,
        }
    }

    /// google.protobuf.Timestamp
    pub fn time(self, path: &[u64]) -> Option<Millis> {
        let time = self.message(path)?;
        let seconds = time.integer(&[1]).filter(|seconds| *seconds > 0)?;
        seconds.checked_mul(1000)?.checked_add(time.integer(&[2]).unwrap_or_default() / 1_000_000)
    }

    fn field(self, path: &[u64]) -> Option<Field<'a>> {
        let (last, parents) = path.split_last()?;
        self.message(parents)?.last(*last)
    }

    /// 同一字段重复出现时，以最后一次为准
    fn last(self, wanted: u64) -> Option<Field<'a>> {
        let (mut rest, mut found) = (self.0, None);
        while let Some((number, field)) = next(&mut rest) {
            if number == wanted {
                found = field.or(found);
            }
        }
        found
    }
}

/// 下一个字段；定长的数值用不到，只给出编号
fn next<'a>(rest: &mut &'a [u8]) -> Option<(u64, Option<Field<'a>>)> {
    let key = varint(rest).filter(|key| key >> 3 > 0)?;
    let field = match key & 7 {
        0 => Some(Field::Integer(varint(rest)?)),
        1 => take(rest, 8).map(|_| None)?,
        5 => take(rest, 4).map(|_| None)?,
        2 => {
            let size = varint(rest)?;
            Some(Field::Bytes(take(rest, size)?))
        }
        _ => return None,
    };
    Some((key >> 3, field))
}

fn take<'a>(rest: &mut &'a [u8], size: u64) -> Option<&'a [u8]> {
    let (taken, left) = rest.split_at_checked(usize::try_from(size).ok()?)?;
    *rest = left;
    Some(taken)
}

pub fn varint(rest: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (byte, left) = rest.split_first()?;
        *rest = left;
        value |= u64::from(byte & 0x7F) << shift;
        if *byte < 0x80 {
            return Some(value);
        }
    }
    None
}
