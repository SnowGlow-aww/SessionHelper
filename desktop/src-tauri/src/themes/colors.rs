//! 颜色换算与对比度。

pub type Rgb = [f64; 3];

/// 解析 #rgb、#rrggbb、#rrggbbaa，返回 0–1 的分量。
pub fn components(text: &str) -> Option<[f64; 4]> {
    let text = text.trim();
    let mut text = text.strip_prefix('#').unwrap_or(text).to_string();
    if text.chars().count() == 3 {
        text = text.chars().flat_map(|c| [c, c]).collect();
    }
    if ![6, 8].contains(&text.len()) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(&text, 16).ok()?;
    let value = if text.len() == 6 { value << 8 | 0xff } else { value };
    Some(value.to_be_bytes().map(|byte| f64::from(byte) / 255.0))
}

pub fn rgb(text: &str) -> Option<Rgb> {
    components(text).map(|c| [c[0], c[1], c[2]])
}

/// alpha 为 1 时写作 #rrggbb，否则为 #rrggbbaa
pub fn hex(color: Rgb, alpha: f64) -> String {
    let byte = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    let text = format!("#{:02x}{:02x}{:02x}", byte(color[0]), byte(color[1]), byte(color[2]));
    if alpha >= 0.999 { text } else { format!("{text}{:02x}", byte(alpha)) }
}

fn linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn encoded(c: f64) -> f64 {
    if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |c: Rgb| 0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2]);
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// OKLCH 色彩空间：调整明度与彩度时色相保持不变。h 为弧度
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

#[allow(clippy::excessive_precision)]
impl Oklch {
    pub fn parse(text: &str) -> Option<Self> {
        let [r, g, b] = rgb(text)?.map(linear);
        let x = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let y = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let z = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let a = 1.9779984951 * x - 2.4285922050 * y + 0.4505937099 * z;
        let bb = 0.0259040371 * x + 0.7827717662 * y - 0.8086757660 * z;
        Some(Oklch { l: 0.2104542553 * x + 0.7936177850 * y - 0.0040720468 * z, c: a.hypot(bb), h: bb.atan2(a) })
    }

    /// 超出 sRGB 范围时逐步降低彩度。
    pub fn rgb(self) -> Rgb {
        let mut chroma = self.c;
        loop {
            let (a, b) = (chroma * self.h.cos(), chroma * self.h.sin());
            let x = (self.l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
            let y = (self.l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
            let z = (self.l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
            let color = [
                4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z,
                -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z,
                -0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z,
            ];
            if chroma < 0.002 || color.iter().all(|c| (-0.0001..=1.0001).contains(c)) {
                return color.map(|c| encoded(c.clamp(0.0, 1.0)));
            }
            chroma *= 0.97;
        }
    }

    pub fn hex(self) -> String {
        hex(self.rgb(), 1.0)
    }
}
