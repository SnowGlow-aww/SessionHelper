//! 图片的读取与裁剪。来源各异的图标裁去四周的空白与淡影，缩至同一大小，显示时才一样大。

use image::imageops::{resize, thumbnail, FilterType};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::io::Cursor;

/// 输出的边长
const SIDE: u32 = 160;
/// 超过此边长的先行缩小，不至于占用过多内存；不足一半的放大一倍，居中时可以精确到半个像素
const WORKING: u32 = 1024;
/// 接受的边长：来自手机的较小，手机已先行缩小
const LARGEST: u32 = 8192;
const LARGEST_FROM_PHONE: u32 = 2048;

/// 裁去四周的空白与淡影，缩至 160 像素见方，输出 PNG；不是图片、过大或几乎看不见的为 `None`。也接受矢量图
pub fn trimmed(image: &[u8]) -> Option<Vec<u8>> {
    crop(raster(image, LARGEST).or_else(|| vector(image))?)
}

/// 来自手机的图片：较小的上限，只接受位图。重新绘制，不保留原文件
pub fn from_phone(image: &[u8]) -> Option<Vec<u8>> {
    crop(raster(image, LARGEST_FROM_PHONE)?)
}

fn raster(data: &[u8], largest: u32) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(largest), Some(largest));
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let mut image = image.into_rgba8();
    // 以预乘透明度的颜色缩放，透明处的颜色才不会混入边缘
    for pixel in image.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        (0..3).for_each(|index| pixel[index] = ((u32::from(pixel[index]) * alpha + 127) / 255) as u8);
    }
    Some(image)
}

fn vector(data: &[u8]) -> Option<RgbaImage> {
    if !data.windows(4).take(64 << 10).any(|text| text == b"<svg") {
        return None;
    }
    // 不读取图中引用的其他文件
    let mut resolvers = usvg::Resolvers::default();
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = WORKING as f32 / width.max(height);
    let mut canvas = tiny_skia::Pixmap::new((width * scale).ceil() as u32, (height * scale).ceil() as u32)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut canvas.as_mut());
    // 同样是预乘透明度的
    RgbaImage::from_raw(canvas.width(), canvas.height(), canvas.data().to_vec())
}

fn crop(image: RgbaImage) -> Option<Vec<u8>> {
    let longest = image.width().max(image.height());
    let image = if longest == 0 {
        return None;
    } else if longest <= WORKING / 2 {
        resize(&image, image.width() * 2, image.height() * 2, FilterType::Nearest)
    } else if longest > WORKING {
        let fit = |side: u32| (u64::from(side) * u64::from(WORKING)).div_ceil(u64::from(longest)) as u32;
        thumbnail(&image, fit(image.width()), fit(image.height()))
    } else {
        image
    };
    // 以最不透明处的一半为界，淡影在其下；整体半透明的图片也能采用
    let limit = image.pixels().map(|pixel| pixel[3]).max()? / 2;
    if limit <= 8 {
        return None;
    }
    let (mut left, mut top, mut right, mut bottom) = (i64::MAX, i64::MAX, 0, 0);
    for (x, y, _) in image.enumerate_pixels().filter(|(_, _, pixel)| pixel[3] > limit) {
        (left, right, top, bottom) = (left.min(x.into()), right.max(x.into()), top.min(y.into()), bottom.max(y.into()));
    }
    // 不是正方形的居中放置，不拉伸；取景框可能超出原图，其外为透明
    let span = (right - left).max(bottom - top) + 1;
    let (x, y) = ((left + right + 1 - span).div_euclid(2), (top + bottom + 1 - span).div_euclid(2));
    let mut square = RgbaImage::new(span as u32, span as u32);
    for (to_x, to_y, pixel) in square.enumerate_pixels_mut() {
        let (from_x, from_y) = (x + i64::from(to_x), y + i64::from(to_y));
        if (0..i64::from(image.width())).contains(&from_x) && (0..i64::from(image.height())).contains(&from_y) {
            *pixel = *image.get_pixel(from_x as u32, from_y as u32);
        }
    }
    let mut result = resize(&square, SIDE, SIDE, if square.width() < SIDE { FilterType::CatmullRom } else { FilterType::Lanczos3 });
    for pixel in result.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        *pixel = if alpha == 0 { Rgba([0; 4]) } else { Rgba([0, 1, 2, 3].map(|index| if index == 3 { pixel[3] } else { ((u32::from(pixel[index]) * 255 + alpha / 2) / alpha).min(255) as u8 })) };
    }
    let mut png = Cursor::new(vec![]);
    result.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// 左上角为原点；各块依次为颜色与左、上、宽、高
    pub fn png(width: u32, height: u32, fills: &[([u8; 4], [u32; 4])]) -> Vec<u8> {
        let mut image = RgbaImage::new(width, height);
        for (color, [x, y, w, h]) in fills {
            (*y..y + h).flat_map(|y| (*x..x + w).map(move |x| (x, y))).for_each(|(x, y)| image.put_pixel(x, y, Rgba(*color)));
        }
        let mut out = Cursor::new(vec![]);
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn read(png: &[u8]) -> RgbaImage {
        let image = image::load_from_memory(png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (SIDE, SIDE));
        image
    }

    fn trim(width: u32, height: u32, fills: &[([u8; 4], [u32; 4])]) -> RgbaImage {
        read(&trimmed(&png(width, height, fills)).unwrap())
    }

    /// 不透明部分的范围：左、上、右、下
    fn near(image: &RgbaImage, expected: [u32; 4], slack: u32) {
        let inside: Vec<_> = image.enumerate_pixels().filter(|(_, _, pixel)| pixel[3] > 127).map(|(x, y, _)| (x, y)).collect();
        let found = [inside.iter().map(|p| p.0).min(), inside.iter().map(|p| p.1).min(), inside.iter().map(|p| p.0).max(), inside.iter().map(|p| p.1).max()].map(Option::unwrap);
        assert!(found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= slack), "{found:?} {expected:?}");
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const WHOLE: [u32; 4] = [0, 0, 159, 159];

    #[test]
    fn margins_are_removed() {
        near(&trim(100, 100, &[(RED, [0, 0, 100, 100])]), WHOLE, 0);
        let inset = trim(200, 200, &[(RED, [20, 90, 60, 30]), (BLUE, [20, 120, 60, 30])]);
        near(&inset, WHOLE, 1);
        assert!(inset.get_pixel(80, 20)[0] > 200 && inset.get_pixel(80, 140)[2] > 200 && inset.get_pixel(80, 20)[2] < 80, "上下不颠倒"); // 不译
        let sides = trim(200, 200, &[(RED, [100, 10, 40, 80]), (BLUE, [140, 10, 40, 80])]);
        assert!(sides.get_pixel(20, 80)[0] > 200 && sides.get_pixel(140, 80)[2] > 200, "左右不颠倒"); // 不译
        // 淡影不计入图标的大小
        near(&trim(200, 200, &[([0, 0, 0, 51], [10, 10, 180, 180]), (RED, [50, 50, 100, 100])]), WHOLE, 1);
        near(&trim(300, 100, &[(RED, [0, 0, 300, 100])]), [0, 53, 159, 106], 1);
        near(&trim(50, 100, &[(RED, [0, 0, 50, 100])]), [40, 0, 119, 159], 1);
        near(&trim(400, 100, &[(RED, [300, 20, 60, 60])]), WHOLE, 1);
        near(&trim(3000, 2400, &[(RED, [600, 300, 1200, 1200])]), WHOLE, 1);
    }

    #[test]
    fn unusual_pictures() {
        near(&trim(1, 1, &[(RED, [0, 0, 1, 1])]), WHOLE, 0);
        near(&trim(2, 3, &[(RED, [0, 0, 2, 3])]), [27, 0, 132, 159], 2);
        trim(256, 256, &[(RED, [200, 7, 1, 1])]);
        trim(3000, 1, &[(RED, [0, 0, 3000, 1])]);
        // 整体半透明的同样采用，几乎看不见的不采用
        let faint = trim(64, 64, &[([0, 0, 0, 102], [8, 40, 16, 16])]);
        assert!([(80, 80), (3, 3), (156, 156)].iter().all(|(x, y)| faint.get_pixel(*x, *y)[3].abs_diff(102) < 13));
        assert!(trimmed(&png(64, 64, &[([0, 0, 0, 5], [8, 8, 40, 40])])).is_none());
        assert!(trimmed(&png(64, 64, &[])).is_none() && trimmed(b"").is_none() && trimmed(b"text").is_none());
        // 半透明的边缘不带黑边
        let soft = trim(200, 200, &[([255, 255, 255, 128], [0, 0, 200, 200]), ([255, 255, 255, 255], [40, 40, 120, 120])]);
        assert!(soft.pixels().filter(|pixel| pixel[3] > 20).all(|pixel| pixel[0] > 240));
    }

    #[test]
    fn vectors_and_limits() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect x="10" y="10" width="20" height="20" fill="#00f"/></svg>"##;
        let drawn = read(&trimmed(svg).unwrap());
        near(&drawn, WHOLE, 1);
        assert_eq!(drawn.get_pixel(80, 80).0, BLUE);
        // 手机传来的只接受位图，边长至多 2048
        assert!(from_phone(svg).is_none());
        assert!(from_phone(&png(2048, 1, &[(RED, [0, 0, 2048, 1])])).is_some() && from_phone(&png(2049, 1, &[(RED, [0, 0, 2049, 1])])).is_none());
        assert_eq!(from_phone(&png(9, 9, &[(RED, [0, 0, 9, 9])])), trimmed(&png(9, 9, &[(RED, [0, 0, 9, 9])])));
    }
}
