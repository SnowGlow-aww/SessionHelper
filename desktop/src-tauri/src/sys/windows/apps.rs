//! 各工具桌面应用的图标，取自“应用”文件夹（即开始菜单中的全部应用），商店应用与一般安装的应用由此得到同样的结果。

use super::handle::wide;
use super::rules;
use crate::contract::Tool;
use image::{ImageFormat, RgbaImage};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::{BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SHGetKnownFolderItem, KF_FLAG_DEFAULT, SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};

/// 在本线程使用 COM，离开作用域即结束
pub struct Com(bool);

impl Com {
    pub fn multithreaded() -> Self {
        // SAFETY: 与 Drop 中的 CoUninitialize 成对；本线程已以另一方式初始化时返回错误，此时不必、也不可再结束
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }

    /// 外壳的对象须在单线程单元中使用
    fn apartment() -> Self {
        // SAFETY: 同上
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: 与成功的 CoInitializeEx 成对，在同一线程
            unsafe { CoUninitialize() };
        }
    }
}

/// 开始菜单中有以此标识登记的应用。标识由安装包写入快捷方式，从源码运行时没有
pub fn is_registered(id: &str) -> bool {
    let path = wide(&format!(r"shell:AppsFolder\{id}"));
    apart(move || {
        // SAFETY: 路径以零结尾，在调用期间有效
        unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None) }.is_ok()
    })
    .unwrap_or(false)
}

/// 在单独的线程中使用外壳的对象：调用方的线程可能已以另一方式使用 COM
fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let thread = std::thread::spawn(|| {
        let _com = Com::apartment();
        work()
    });
    thread.join().ok()
}

type Found = HashMap<Tool, (String, Vec<u8>)>;

/// 列出全部应用约需十分之一秒，而图标很少改变，因此隔十分钟才重新读取
#[derive(Default)]
pub struct Icons(Mutex<Option<(Instant, Found)>>);

impl Icons {
    pub fn get(&self, tool: Tool) -> Option<(String, Vec<u8>)> {
        let mut known = self.0.lock().unwrap();
        if known.as_ref().is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(600)) {
            *known = Some((Instant::now(), apart(|| find().unwrap_or_default()).unwrap_or_default()));
        }
        known.as_ref()?.1.get(&tool).cloned()
    }
}

fn find() -> windows::core::Result<Found> {
    let mut found = Found::new();
    // SAFETY: 参数都为静态的标识或空
    let items: IEnumShellItems = unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        folder.BindToHandler(None, &BHID_EnumItems)?
    };
    loop {
        let mut next = [None];
        let mut count = 0;
        // SAFETY: 数组可写，其长度由切片给出；没有更多时 count 为零
        let result = unsafe { items.Next(&mut next, Some(&mut count)) };
        let Some(item) = next[0].take().filter(|_| result.is_ok() && count == 1) else { break };
        let Some(id) = identifier(&item) else { continue };
        for tool in [Tool::Claude, Tool::Codex, Tool::Antigravity] {
            if rules::is_desktop_app(tool, &id) && !found.contains_key(&tool) {
                if let Some(png) = icon(&item) {
                    let digest = ring::digest::digest(&ring::digest::SHA256, &png);
                    let mark = digest.as_ref()[..8].iter().map(|byte| format!("{byte:02x}")).collect::<String>();
                    found.insert(tool, (format!("{id} {mark}"), png));
                }
            }
        }
    }
    Ok(found)
}

/// 商店应用为“包家族名!入口”，其余为安装时登记的名称或程序的路径
fn identifier(item: &IShellItem) -> Option<String> {
    // SAFETY: 成功时得到以零结尾、由 CoTaskMemAlloc 分配的字符串，读取后释放一次
    unsafe {
        let name = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?;
        let text = String::from_utf16_lossy(name.as_wide());
        CoTaskMemFree(Some(name.0.cast()));
        Some(text)
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: 位图由 GetImage 交给调用方，只在此处删除一次
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

fn icon(item: &IShellItem) -> Option<Vec<u8>> {
    let factory: IShellItemImageFactory = item.cast().ok()?;
    // SAFETY: 成功时返回的位图归调用方
    let bitmap = Bitmap(unsafe { factory.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) }.ok()?);
    let mut size = BITMAP::default();
    // SAFETY: 位图有效；结构可写，大小如实给出
    if unsafe { GetObjectW(bitmap.0.into(), size_of::<BITMAP>() as i32, Some((&raw mut size).cast())) } == 0 {
        return None;
    }
    let (width, height) = (u32::try_from(size.bmWidth).ok()?, size.bmHeight.unsigned_abs());
    if width == 0 || height == 0 || width > 2048 || height > 2048 {
        return None;
    }
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // 高度为负表示自上而下
    let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: width as i32, biHeight: -(height as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    // SAFETY: 缓冲区恰为 height 行、每行 width 个 32 位像素；设备上下文取得后随即释放
    let lines = unsafe {
        let screen = GetDC(None);
        let lines = GetDIBits(screen, bitmap.0, 0, height, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        lines
    };
    if lines != height as i32 {
        return None;
    }
    rules::picture(&mut pixels);
    let mut png = Cursor::new(vec![]);
    RgbaImage::from_raw(width, height, pixels)?.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}
