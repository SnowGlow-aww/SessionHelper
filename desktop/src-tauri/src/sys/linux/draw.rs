//! 托盘图标：以颜色区分正常、有等待与有暂停，其上画一个数。面板可深可浅，而托盘的约定中没有告知深浅的办法，因此自带底色。
//! 数字以线条画出，不取用系统的字体：各发行版所带的字体不同，也未必装有。

use crate::sys::TrayMark;
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// 各种面板高度与缩放所用的大小，由面板取最接近的
pub const SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];

/// 数字所占的格子为 4 × 6
const WIDTH: f32 = 4.0;
const HEIGHT: f32 = 6.0;

fn digit(number: u32) -> Option<Path> {
    let mut path = PathBuilder::new();
    match number {
        0 => {
            path.move_to(2.0, 0.0);
            path.cubic_to(3.4, 0.0, 4.0, 1.2, 4.0, 3.0);
            path.cubic_to(4.0, 4.8, 3.4, 6.0, 2.0, 6.0);
            path.cubic_to(0.6, 6.0, 0.0, 4.8, 0.0, 3.0);
            path.cubic_to(0.0, 1.2, 0.6, 0.0, 2.0, 0.0);
            path.close();
        }
        1 => {
            path.move_to(0.7, 1.5);
            path.line_to(2.5, 0.0);
            path.line_to(2.5, 6.0);
        }
        2 => {
            path.move_to(0.1, 1.5);
            path.cubic_to(0.3, -0.5, 3.9, -0.6, 3.9, 1.7);
            path.cubic_to(3.9, 3.2, 1.9, 4.2, 0.1, 6.0);
            path.line_to(4.0, 6.0);
        }
        3 => {
            path.move_to(0.2, 0.8);
            path.cubic_to(1.2, -0.4, 3.7, -0.2, 3.7, 1.4);
            path.cubic_to(3.7, 2.5, 2.8, 2.8, 1.6, 2.8);
            path.cubic_to(2.9, 2.8, 4.0, 3.2, 4.0, 4.4);
            path.cubic_to(4.0, 6.3, 1.1, 6.5, 0.0, 5.1);
        }
        4 => {
            path.move_to(3.0, 6.0);
            path.line_to(3.0, 0.0);
            path.line_to(0.0, 4.2);
            path.line_to(4.2, 4.2);
        }
        5 => {
            path.move_to(3.7, 0.0);
            path.line_to(0.8, 0.0);
            path.line_to(0.5, 2.7);
            path.cubic_to(1.5, 1.9, 4.0, 1.9, 4.0, 4.0);
            path.cubic_to(4.0, 6.3, 1.1, 6.5, 0.0, 5.1);
        }
        6 | 9 => {
            path.move_to(3.2, 0.0);
            path.cubic_to(1.2, 0.9, 0.0, 2.5, 0.0, 4.05);
            path.push_circle(2.0, 4.05, 1.95);
        }
        7 => {
            path.move_to(0.0, 0.0);
            path.line_to(4.0, 0.0);
            path.line_to(1.5, 6.0);
        }
        _ => {
            path.push_circle(2.0, 1.45, 1.45);
            path.push_circle(2.0, 4.3, 1.75);
        }
    }
    let path = path.finish()?;
    if number == 9 {
        return path.transform(Transform::from_rotate_at(180.0, WIDTH / 2.0, HEIGHT / 2.0));
    }
    Some(path)
}

/// 圆角方形
fn plate(edge: f32, inset: f32) -> Option<Path> {
    let (low, high, radius) = (inset, edge - inset, (edge - 2.0 * inset) * 0.26);
    // 以三次曲线近似四分之一圆
    let bend = radius * 0.448;
    let mut path = PathBuilder::new();
    path.move_to(low + radius, low);
    path.line_to(high - radius, low);
    path.cubic_to(high - bend, low, high, low + bend, high, low + radius);
    path.line_to(high, high - radius);
    path.cubic_to(high, high - bend, high - bend, high, high - radius, high);
    path.line_to(low + radius, high);
    path.cubic_to(low + bend, high, low, high - bend, low, high - radius);
    path.line_to(low, low + radius);
    path.cubic_to(low, low + bend, low + bend, low, low + radius, low);
    path.close();
    path.finish()
}

pub fn draw(mark: TrayMark, count: u32, size: u32) -> Option<Pixmap> {
    let mut image = Pixmap::new(size, size)?;
    let edge = size as f32;
    let ground = match mark {
        TrayMark::Normal => Color::from_rgba8(0x2f, 0x35, 0x42, 255),
        TrayMark::Waiting => Color::from_rgba8(0xd9, 0x6c, 0x0b, 255),
        TrayMark::Paused => Color::from_rgba8(0x2f, 0x74, 0xe0, 255),
    };
    let colored = |color: Color| {
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color(color);
        paint
    };
    let white = colored(Color::WHITE);
    let line = |width: f32| Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    let place = Transform::identity();
    image.fill_path(&plate(edge, 0.0)?, &colored(ground), FillRule::Winding, place, None);
    if mark == TrayMark::Normal {
        // 底色与深色面板相近，加一道浅边
        let width = (edge / 24.0).max(1.0);
        image.stroke_path(&plate(edge, width / 2.0)?, &colored(Color::from_rgba8(255, 255, 255, 70)), &line(width), place, None);
    }

    if count > 0 {
        let count = count.min(99);
        let digits: Vec<u32> = if count > 9 { vec![count / 10, count % 10] } else { vec![count] };
        // 两位数须窄一些
        let (height, narrow) = if digits.len() == 1 { (0.56 * edge, 1.0) } else { (0.5 * edge, 0.82) };
        let scale = height / HEIGHT;
        let (width, gap) = (WIDTH * scale * narrow, 0.14 * edge);
        let mut left = (edge - width * digits.len() as f32 - gap * (digits.len() - 1) as f32) / 2.0;
        for number in digits {
            // 线条的粗细不随横向压缩改变，因此先变形再描边
            let path = digit(number)?.transform(Transform::from_row(scale * narrow, 0.0, 0.0, scale, left, (edge - height) / 2.0))?;
            image.stroke_path(&path, &white, &line(edge * 0.095), place, None);
            left += width + gap;
        }
    } else if mark == TrayMark::Paused {
        for left in [0.3, 0.57] {
            let bar = PathBuilder::from_rect(Rect::from_xywh(left * edge, 0.27 * edge, 0.13 * edge, 0.46 * edge)?);
            image.fill_path(&bar, &white, FillRule::Winding, place, None);
        }
    } else {
        // 应用的标志：一处分出三路
        let (from, to) = ((0.28 * edge, 0.5 * edge), 0.74 * edge);
        for y in [0.25, 0.5, 0.75] {
            let mut path = PathBuilder::new();
            path.move_to(from.0, from.1);
            path.cubic_to(0.5 * edge, from.1, 0.48 * edge, y * edge, to, y * edge);
            image.stroke_path(&path.finish()?, &colored(Color::from_rgba8(255, 255, 255, 150)), &line(edge * 0.06), place, None);
            image.fill_path(&PathBuilder::from_circle(to, y * edge, edge * 0.085)?, &white, FillRule::Winding, place, None);
        }
        image.fill_path(&PathBuilder::from_circle(from.0, from.1, edge * 0.12)?, &white, FillRule::Winding, place, None);
    }
    Some(image)
}

/// 托盘所用的格式：依次为不透明度、红、绿、蓝，颜色没有预先乘以不透明度
pub fn argb(image: &Pixmap) -> Vec<u8> {
    image.pixels().iter().map(|pixel| pixel.demultiply()).flat_map(|pixel| [pixel.alpha(), pixel.red(), pixel.green(), pixel.blue()]).collect()
}
