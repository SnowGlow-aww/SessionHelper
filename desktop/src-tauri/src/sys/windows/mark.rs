//! 托盘图标的画法。图标只有 16 像素见方（随缩放增大），因此以整块颜色区分状态，其上只画一个数。
//! 字形取自系统字体，由调用方提供；没有时只画状态。不调用系统接口，任何系统上都能测试。

use crate::sys::TrayMark;
use ab_glyph::{point, Font, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// 图标的边长：16 像素乘以缩放
pub fn side(dpi: u32) -> u32 {
    (dpi.max(96) * 16 / 96).clamp(16, 64)
}

/// 返回 RGBA（透明度未乘入颜色），边长为 side。light 为任务栏为浅色
pub fn draw(side: u32, light: bool, mark: TrayMark, count: u32, font: Option<&impl Font>) -> Vec<u8> {
    let mut picture = Pixmap::new(side, side).expect("边长大于零"); // 不译
    let plain = if light { Color::from_rgba8(26, 26, 26, 255) } else { Color::WHITE };
    let digits = font.filter(|_| count > 0);
    match (mark, digits) {
        (TrayMark::Normal, None) => bubble(&mut picture, plain),
        // 数字处镂空，露出任务栏，深浅两种任务栏上都清楚
        (TrayMark::Normal, Some(font)) => {
            block(&mut picture, plain);
            number(&mut picture, font, count, None);
        }
        (TrayMark::Waiting, digits) => {
            block(&mut picture, Color::from_rgba8(255, 171, 74, 255));
            match digits {
                Some(font) => number(&mut picture, font, count, Some([32, 20, 0])),
                None => exclamation(&mut picture),
            }
        }
        (TrayMark::Paused, digits) => {
            block(&mut picture, Color::from_rgba8(217, 60, 70, 255));
            match digits {
                Some(font) => number(&mut picture, font, count, Some([255, 255, 255])),
                None => pause(&mut picture),
            }
        }
    }
    picture.pixels().iter().flat_map(|pixel| { let color = pixel.demultiply(); [color.red(), color.green(), color.blue(), color.alpha()] }).collect()
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color(color);
    paint
}

fn rounded(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    // 以二次曲线近似四分之一圆，此尺寸下看不出差别
    let (right, bottom) = (x + width, y + height);
    let mut path = PathBuilder::new();
    path.move_to(x + radius, y);
    path.line_to(right - radius, y);
    path.quad_to(right, y, right, y + radius);
    path.line_to(right, bottom - radius);
    path.quad_to(right, bottom, right - radius, bottom);
    path.line_to(x + radius, bottom);
    path.quad_to(x, bottom, x, bottom - radius);
    path.line_to(x, y + radius);
    path.quad_to(x, y, x + radius, y);
    path.close();
    path.finish()
}

fn fill(picture: &mut Pixmap, path: Option<Path>, color: Color) {
    if let Some(path) = path {
        picture.fill_path(&path, &paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

fn block(picture: &mut Pixmap, color: Color) {
    let side = picture.width() as f32;
    fill(picture, rounded(0.0, 0.0, side, side, side * 0.26), color);
}

/// 没有运行中的会话：对话气泡的轮廓
fn bubble(picture: &mut Pixmap, color: Color) {
    let side = picture.width() as f32;
    let unit = side / 16.0;
    // 线宽取整像素并落在像素之上，否则发虚
    let width = (1.4 * unit).round().max(1.0);
    let (left, top) = ((1.0 * unit).round() + width / 2.0, (1.0 * unit).round() + width / 2.0);
    let (right, bottom) = (side - left, (12.0 * unit).round() - width / 2.0);
    let (radius, tail) = (3.2 * unit, 3.2 * unit);
    let mut path = PathBuilder::new();
    path.move_to(left + radius, top);
    path.line_to(right - radius, top);
    path.quad_to(right, top, right, top + radius);
    path.line_to(right, bottom - radius);
    path.quad_to(right, bottom, right - radius, bottom);
    path.line_to(left + 3.4 * unit + tail, bottom);
    path.line_to(left + 3.0 * unit, bottom + tail);
    path.line_to(left + 3.0 * unit, bottom);
    path.quad_to(left, bottom, left, bottom - radius);
    path.line_to(left, top + radius);
    path.quad_to(left, top, left + radius, top);
    path.close();
    if let Some(path) = path.finish() {
        let stroke = Stroke { width, line_join: tiny_skia::LineJoin::Round, ..Stroke::default() };
        picture.stroke_path(&path, &paint(color), &stroke, Transform::identity(), None);
    }
}

fn bars(picture: &mut Pixmap, color: Color, bars: &[(f32, f32, f32, f32)]) {
    for (x, y, width, height) in bars {
        let bar = Rect::from_xywh(x.round(), y.round(), width.round().max(1.0), height.round().max(1.0));
        fill(picture, bar.map(PathBuilder::from_rect), color);
    }
}

fn pause(picture: &mut Pixmap) {
    let unit = picture.width() as f32 / 16.0;
    bars(picture, Color::WHITE, &[(4.0 * unit, 4.0 * unit, 3.0 * unit, 8.0 * unit), (9.0 * unit, 4.0 * unit, 3.0 * unit, 8.0 * unit)]);
}

fn exclamation(picture: &mut Pixmap) {
    let unit = picture.width() as f32 / 16.0;
    bars(picture, Color::from_rgba8(32, 20, 0, 255), &[(7.0 * unit, 3.0 * unit, 2.0 * unit, 6.0 * unit), (7.0 * unit, 11.0 * unit, 2.0 * unit, 2.0 * unit)]);
}

/// 至多两位，更多的写作 99。color 为 `None` 时镂空
fn number(picture: &mut Pixmap, font: &impl Font, count: u32, color: Option<[u8; 3]>) {
    let (text, side) = (count.min(99).to_string(), picture.width() as f32);
    // 数字的高度取整像素、底边落在像素之上，否则上下边缘发虚；以没有圆弧的“1”量取
    let unit = font.as_scaled(PxScale::from(100.0));
    let Some(one) = unit.outline_glyph(unit.scaled_glyph('1')).map(|glyph| glyph.px_bounds().height()) else { return };
    let height = (side * 0.57).round();
    let vertical = height / one * 100.0;
    // 左右各留一成；两位数略窄于原本的字形
    let ink = |scale: PxScale| {
        let scaled = font.as_scaled(scale);
        let (mut x, mut bounds) = (0.0, None::<(f32, f32)>);
        let mut glyphs = vec![];
        for digit in text.chars() {
            let mut glyph = scaled.scaled_glyph(digit);
            glyph.position = point(x, 0.0);
            x += scaled.h_advance(glyph.id);
            if let Some(outline) = scaled.outline_glyph(glyph) {
                let own = outline.px_bounds();
                bounds = Some(bounds.map_or((own.min.x, own.max.x), |(left, right)| (left.min(own.min.x), right.max(own.max.x))));
                glyphs.push(outline);
            }
        }
        (glyphs, bounds.unwrap_or_default())
    };
    let (_, (left, right)) = ink(PxScale::from(vertical));
    let room = side * 0.82;
    let scale = PxScale { x: vertical * (room / (right - left)).min(1.0), y: vertical };
    let (glyphs, (left, right)) = ink(scale);
    let (dx, dy) = (((side - (right - left)) / 2.0 - left).round(), ((side + height) / 2.0).round());
    let width = picture.width() as i32;
    for glyph in glyphs {
        let corner = glyph.px_bounds().min;
        glyph.draw(|x, y, coverage| {
            let (x, y) = ((corner.x + dx) as i32 + x as i32, (corner.y + dy) as i32 + y as i32);
            if !(0..width).contains(&x) || !(0..width).contains(&y) {
                return;
            }
            let pixel = &mut picture.data_mut()[((y * width + x) * 4) as usize..][..4];
            let keep = 1.0 - coverage.clamp(0.0, 1.0);
            // 各分量已乘入透明度
            for (at, part) in pixel.iter_mut().enumerate() {
                let over = color.map_or(0.0, |color| if at < 3 { f32::from(color[at]) } else { 255.0 });
                *part = (f32::from(*part) * keep + over * (1.0 - keep)).round() as u8;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::FontVec;

    fn font() -> Option<FontVec> {
        let files = [r"C:\Windows\Fonts\seguisb.ttf", r"C:\Windows\Fonts\segoeuib.ttf", "/System/Library/Fonts/HelveticaNeue.ttc", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"];
        files.iter().find_map(|file| FontVec::try_from_vec_and_index(std::fs::read(file).ok()?, u32::from(file.ends_with(".ttc"))).ok())
    }

    #[test]
    fn sides() {
        assert_eq!([0, 96, 120, 144, 192, 2000].map(side), [16, 16, 20, 24, 32, 64]);
    }

    #[test]
    fn states_look_different() {
        let marks = [TrayMark::Normal, TrayMark::Waiting, TrayMark::Paused];
        for side in [16, 20, 24, 32, 48] {
            let plain = marks.map(|mark| draw(side, false, mark, 0, None::<&FontVec>));
            assert!(plain.iter().all(|picture| picture.len() == (side * side * 4) as usize && picture.chunks(4).any(|pixel| pixel[3] == 255)));
            assert!(plain[0] != plain[1] && plain[1] != plain[2]);
            let Some(font) = font() else { continue };
            for mark in marks {
                let numbers = [1, 7, 12, 99].map(|count| draw(side, false, mark, count, Some(&font)));
                assert!((1..4).all(|at| numbers[at] != numbers[at - 1]));
                assert_eq!(draw(side, false, mark, 4000, Some(&font)), numbers[3]);
                // 四角仍为透明，数字没有写到边缘之外
                assert!(numbers.iter().all(|picture| picture[3] < 40));
            }
            assert_ne!(draw(side, true, TrayMark::Normal, 3, Some(&font)), draw(side, false, TrayMark::Normal, 3, Some(&font)));
        }
    }

    /// 写出一张对照图供目视：`SESSIONS_HELPER_MARKS=<文件夹> cargo test states_can_be_seen`
    #[test]
    fn states_can_be_seen() {
        let Some(folder) = std::env::var_os("SESSIONS_HELPER_MARKS") else { return };
        let (font, zoom, cell) = (font(), 6, 34);
        let cases = [(TrayMark::Normal, 0), (TrayMark::Normal, 3), (TrayMark::Normal, 12), (TrayMark::Normal, 88), (TrayMark::Waiting, 0), (TrayMark::Waiting, 1), (TrayMark::Waiting, 24), (TrayMark::Paused, 0), (TrayMark::Paused, 5), (TrayMark::Paused, 17)];
        let rows = [(16, false), (16, true), (20, false), (24, true), (32, false), (32, true)];
        let mut sheet = image::RgbaImage::new(cases.len() as u32 * cell * zoom, rows.len() as u32 * cell * zoom);
        for (row, (side, light)) in rows.into_iter().enumerate() {
            let ground = if light { 238.0 } else { 32.0 };
            for (column, (mark, count)) in cases.into_iter().enumerate() {
                let picture = draw(side, light, mark, count, font.as_ref());
                for (x, y) in (0..cell).flat_map(|x| (0..cell).map(move |y| (x, y))) {
                    let pixel = if x < side && y < side { picture[((y * side + x) * 4) as usize..][..4].try_into().unwrap() } else { [0; 4] };
                    let alpha = f32::from(pixel[3]) / 255.0;
                    let shown = [0, 1, 2].map(|at| (f32::from(pixel[at]) * alpha + ground * (1.0 - alpha)) as u8);
                    for (i, j) in (0..zoom).flat_map(|i| (0..zoom).map(move |j| (i, j))) {
                        sheet.put_pixel((column as u32 * cell + x) * zoom + i, (row as u32 * cell + y) * zoom + j, image::Rgba([shown[0], shown[1], shown[2], 255]));
                    }
                }
            }
        }
        sheet.save(std::path::Path::new(&folder).join("marks.png")).unwrap();
    }
}
