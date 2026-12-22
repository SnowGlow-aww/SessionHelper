//! 由另一进程的内存取得其环境变量与当前文件夹：自进程环境块（PEB）找到启动参数，再读出所需的部分。
//!
//! 偏移取自公开的调试符号，自 Windows Vista 起没有变过。读取由调用方提供，因此任何系统上都能以构造的内容测试。

use super::table::{u16_at, u32_at, u64_at, wide};
use crate::sys::Read;
use std::collections::HashMap;

/// 读取目标进程中 at 处的 length 个字节
pub trait Memory {
    fn read(&self, at: u64, length: usize) -> Read<Vec<u8>>;
}

/// 64 位与 32 位程序（在 64 位系统上）的位置不同
struct Layout {
    wide: bool,
    parameters: usize,
    folder: usize,
    environment: usize,
    environment_size: usize,
}

const NATIVE: Layout = Layout { wide: true, parameters: 0x20, folder: 0x38, environment: 0x80, environment_size: 0x3F0 };
const WOW64: Layout = Layout { wide: false, parameters: 0x10, folder: 0x24, environment: 0x48, environment_size: 0x290 };

/// 环境变量没有总长的限制，超过此数的视为读错了位置
const LIMIT: usize = 4 << 20;

/// 目标进程的 PEB。32 位程序另有一份，其中的当前文件夹才会更新
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub address: u64,
    pub is_32_bit: bool,
}

macro_rules! value {
    ($read:expr) => {
        match $read {
            Read::Value(value) => value,
            Read::Missing => return Read::Missing,
            Read::Denied => return Read::Denied,
        }
    };
}

impl Block {
    fn layout(&self) -> &'static Layout {
        if self.is_32_bit { &WOW64 } else { &NATIVE }
    }

    /// 启动参数的开头 length 个字节
    fn parameters(&self, memory: &impl Memory, length: usize) -> Read<Vec<u8>> {
        let layout = self.layout();
        let pointer = value!(memory.read(self.address + layout.parameters as u64, if layout.wide { 8 } else { 4 }));
        match pointer_at(&pointer, 0, layout) {
            Some(address) if address != 0 => memory.read(address, length),
            _ => Read::Missing,
        }
    }

    pub fn folder(&self, memory: &impl Memory) -> Read<String> {
        let layout = self.layout();
        let parameters = value!(self.parameters(memory, layout.folder + 16));
        let length = u16_at(&parameters, layout.folder).unwrap_or(0);
        let address = pointer_at(&parameters, layout.folder + if layout.wide { 8 } else { 4 }, layout).unwrap_or(0);
        if length == 0 || address == 0 {
            return Read::Missing;
        }
        let text = value!(memory.read(address, usize::from(length)));
        let text = String::from_utf16_lossy(&wide(&text, 0, text.len()).unwrap_or_default());
        // 系统总是以反斜杠结尾；只有盘符的（如 C:\）须保留
        Read::Value(if text.len() > 3 { text.trim_end_matches('\\').to_string() } else { text })
    }

    /// 只取 names 中的变量，其余内容随即清除
    pub fn environment(&self, memory: &impl Memory, names: &[&str]) -> Read<HashMap<String, String>> {
        let layout = self.layout();
        let parameters = value!(self.parameters(memory, layout.environment_size + 8));
        let address = pointer_at(&parameters, layout.environment, layout).unwrap_or(0);
        let size = pointer_at(&parameters, layout.environment_size, layout).unwrap_or(0);
        if address == 0 || size == 0 || size > LIMIT as u64 {
            return Read::Missing;
        }
        let mut bytes = value!(memory.read(address, size as usize));
        let mut text = wide(&bytes, 0, bytes.len()).unwrap_or_default();
        let found = variables(&text, names);
        bytes.fill(0);
        text.fill(0);
        // 不让编译器略去以上的清除
        std::hint::black_box((&bytes, &text));
        Read::Value(found)
    }
}

fn pointer_at(data: &[u8], at: usize, layout: &Layout) -> Option<u64> {
    if layout.wide { u64_at(data, at) } else { u32_at(data, at).map(u64::from) }
}

/// 环境变量的排列为“名称=内容”，各以零结尾，空的一项表示结束。名称不分大小写；以等号开头的是各盘的当前文件夹
fn variables(block: &[u16], names: &[&str]) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for item in block.split(|unit| *unit == 0).take_while(|item| !item.is_empty()) {
        let Some(equals) = item.iter().skip(1).position(|unit| *unit == u16::from(b'=')).map(|at| at + 1) else { continue };
        let same = |name: &&&str| name.len() == equals && name.bytes().zip(&item[..equals]).all(|(a, b)| u8::try_from(*b).is_ok_and(|b| a.eq_ignore_ascii_case(&b)));
        if let Some(name) = names.iter().find(same) {
            found.insert(name.to_string(), String::from_utf16_lossy(&item[equals + 1..]));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 若干段内存；段与段之间不可读
    #[derive(Default)]
    struct Fake(Vec<(u64, Vec<u8>)>);

    impl Memory for Fake {
        fn read(&self, at: u64, length: usize) -> Read<Vec<u8>> {
            let found = self.0.iter().find_map(|(start, data)| data.get(usize::try_from(at.checked_sub(*start)?).ok()?..)?.get(..length));
            found.map_or(Read::Missing, |data| Read::Value(data.to_vec()))
        }
    }

    fn units(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn process(is_32_bit: bool, folder: &str, environment: &str) -> (Fake, Block) {
        let layout = if is_32_bit { &WOW64 } else { &NATIVE };
        let pointer = |data: &mut Vec<u8>, at: usize, value: u64| {
            let bytes = value.to_le_bytes();
            data[at..at + if layout.wide { 8 } else { 4 }].copy_from_slice(&bytes[..if layout.wide { 8 } else { 4 }]);
        };
        let (folder, environment) = (units(folder), units(environment));
        let (mut block, mut parameters) = (vec![0; 0x80], vec![0; 0x400]);
        pointer(&mut block, layout.parameters, 0x2_0000);
        parameters[layout.folder..layout.folder + 2].copy_from_slice(&(folder.len() as u16).to_le_bytes());
        pointer(&mut parameters, layout.folder + if layout.wide { 8 } else { 4 }, 0x3_0000);
        pointer(&mut parameters, layout.environment, 0x4_0000);
        pointer(&mut parameters, layout.environment_size, environment.len() as u64);
        (Fake(vec![(0x1_0000, block), (0x2_0000, parameters), (0x3_0000, folder), (0x4_0000, environment)]), Block { address: 0x1_0000, is_32_bit })
    }

    #[test]
    fn folders_and_variables() {
        for is_32_bit in [false, true] {
            let (memory, block) = process(is_32_bit, "C:\\工作\\项目\\", "=C:=C:\\工作\0Claude_Pid=42\0CODEX_HOME=D:\\a=b\0SECRET=1\0CLAUDE_PID2=9\0EMPTY=\0\0CODEX_HOME=later\0");
            assert_eq!(block.folder(&memory), Read::Value("C:\\工作\\项目".into()));
            let Read::Value(found) = block.environment(&memory, &["CLAUDE_PID", "CODEX_HOME", "EMPTY", "NONE"]) else { panic!() };
            assert_eq!(found, HashMap::from([("CLAUDE_PID", "42"), ("CODEX_HOME", "D:\\a=b"), ("EMPTY", "")].map(|(name, value)| (name.to_string(), value.to_string()))));
        }
        assert_eq!(process(false, "C:\\", "A=1\0\0").1.folder(&process(false, "C:\\", "A=1\0\0").0), Read::Value("C:\\".into()));
    }

    #[test]
    fn unreadable_memory() {
        let (_, block) = process(false, "C:\\a", "A=1\0\0");
        assert_eq!(block.folder(&Fake::default()), Read::Missing);
        assert_eq!(block.environment(&Fake::default(), &["A"]), Read::Missing);
        struct Locked;
        impl Memory for Locked {
            fn read(&self, _: u64, _: usize) -> Read<Vec<u8>> {
                Read::Denied
            }
        }
        assert_eq!((block.folder(&Locked), block.environment(&Locked, &["A"])), (Read::Denied, Read::Denied));
        // 长度不合理的不照着读
        let (mut memory, block) = process(false, "C:\\a", "A=1\0\0");
        memory.0[1].1[NATIVE.environment_size..NATIVE.environment_size + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(block.environment(&memory, &["A"]), Read::Missing);
    }
}
