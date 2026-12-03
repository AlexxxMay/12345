//! Текст в эскизах: встроенные шрифты и раскладка строки в замкнутые контуры.
//!
//! Контуры букв берутся из шрифтов TrueType (`glyf`), кривые разбиваются на
//! отрезки. Все встроенные шрифты подготовлены без самопересекающихся контуров,
//! поэтому буквы и их «окна» (о, в, 8…) разбираются на профили обычным
//! способом — по вложенности — и выдавливаются / вырезаются как любой профиль.
//!
//! Высота текста — высота прописной буквы (как в чертёжных шрифтах ГОСТ / ISO).

use crate::math::Vec2;
use crate::ui::font::{Font, ENGINEERING_FONT_DATA, UI_FONT_DATA};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Встроенный шрифт для текста.
pub struct TextFont {
    /// Постоянный идентификатор (записывается в проект).
    pub id: &'static str,
    pub name_ru: &'static str,
    pub name_en: &'static str,
    /// Гарнитура (для подсказки и справки).
    pub family: &'static str,
    data: &'static [u8],
}

/// Набор шрифтов текста. Порядок — порядок в списке выбора; индекс 0 — запасной.
pub static TEXT_FONTS: [TextFont; 8] = [
    TextFont { id: "sans", name_ru: "Стандартный", name_en: "Standard", family: "DejaVu Sans", data: UI_FONT_DATA },
    TextFont { id: "sans-bold", name_ru: "Жирный", name_en: "Bold", family: "DejaVu Sans Bold", data: include_bytes!("../assets/fonts/text-sans-bold.ttf") },
    TextFont { id: "serif", name_ru: "С засечками", name_en: "Serif", family: "DejaVu Serif", data: include_bytes!("../assets/fonts/text-serif.ttf") },
    TextFont { id: "mono", name_ru: "Моноширинный", name_en: "Monospace", family: "DejaVu Sans Mono", data: include_bytes!("../assets/fonts/text-mono.ttf") },
    TextFont { id: "engineering", name_ru: "Инженерный", name_en: "Engineering", family: "osifont (ISO 3098)", data: ENGINEERING_FONT_DATA },
    TextFont { id: "rounded", name_ru: "Округлый", name_en: "Rounded", family: "Nunito Bold", data: include_bytes!("../assets/fonts/text-rounded.ttf") },
    TextFont { id: "hand", name_ru: "Рукописный", name_en: "Handwritten", family: "Caveat", data: include_bytes!("../assets/fonts/text-hand.ttf") },
    TextFont { id: "display", name_ru: "Плакатный", name_en: "Display", family: "Russo One", data: include_bytes!("../assets/fonts/text-display.ttf") },
];

/// Индекс шрифта по идентификатору (неизвестный — стандартный).
pub fn font_index(id: &str) -> usize {
    TEXT_FONTS.iter().position(|f| f.id == id).unwrap_or(0)
}

/// Идентификатор шрифта по индексу.
pub fn font_id(i: usize) -> &'static str {
    TEXT_FONTS.get(i).unwrap_or(&TEXT_FONTS[0]).id
}

/// Строка, разложенная в контуры: высота прописной = 1, базовая линия y = 0,
/// перо начинается в x = 0. `width` — ширина строки (по ширинам символов).
#[derive(Debug, Default)]
pub struct TextLayout {
    pub contours: Vec<Vec<Vec2>>,
    pub width: f32,
    /// Габарит по y (низ и верх контуров) в долях высоты прописной.
    pub y_min: f32,
    pub y_max: f32,
}

/// Шрифт, загруженный в текущем потоке (у шрифта внутренний кэш с RefCell).
struct Loaded {
    font: Font,
    cap: f32,
}

thread_local! {
    static FONTS: RefCell<Vec<Option<Loaded>>> = RefCell::new((0..TEXT_FONTS.len()).map(|_| None).collect());
    static CACHE: RefCell<HashMap<(String, usize, u32), Arc<TextLayout>>> = RefCell::new(HashMap::new());
}

fn with_font<R>(i: usize, f: impl FnOnce(&Loaded) -> R) -> R {
    FONTS.with(|cell| {
        let mut v = cell.borrow_mut();
        let i = i.min(TEXT_FONTS.len() - 1);
        if v[i].is_none() {
            let font = Font::load(TEXT_FONTS[i].data).or_else(|_| Font::load(UI_FONT_DATA)).expect("встроенный шрифт повреждён");
            let cap = font.cap_height_units();
            v[i] = Some(Loaded { font, cap });
        }
        f(v[i].as_ref().unwrap())
    })
}

/// Удаление совпадающих и лежащих на одной прямой точек замкнутой ломаной.
fn clean_contour(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    let eps = 1e-5;
    let mut changed = true;
    while changed && pts.len() >= 3 {
        changed = false;
        let n = pts.len();
        let mut out: Vec<Vec2> = Vec::with_capacity(n);
        for i in 0..n {
            let prev = if out.is_empty() { pts[(i + n - 1) % n] } else { *out.last().unwrap() };
            let cur = pts[i];
            let next = pts[(i + 1) % n];
            let a = cur - prev;
            let b = next - cur;
            let cross = a.x * b.y - a.y * b.x;
            let dup = a.len() < eps;
            let collinear = cross.abs() <= 1e-7 * (a.len() * b.len()).max(1e-12) && a.dot(b) >= 0.0;
            if dup || collinear {
                changed = true;
                continue;
            }
            out.push(cur);
        }
        pts = out;
    }
    pts
}

/// Раскладка строки шрифтом `font`. `spacing` — дополнительный интервал между
/// символами в долях высоты прописной. Результат кэшируется.
pub fn layout(text: &str, font: usize, spacing: f32) -> Arc<TextLayout> {
    let key = (text.to_string(), font, spacing.to_bits());
    if let Some(l) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return l;
    }
    let mut lay = TextLayout { y_min: 0.0, y_max: 1.0, ..Default::default() };
    let mut pen = 0.0f32;
    let mut first = true;
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            continue;
        }
        // Символа нет в шрифте — берём его из стандартного (если там есть).
        let use_font = if with_font(font, |l| l.font.has_glyph(ch)) || ch == ' ' { font } else if with_font(0, |l| l.font.has_glyph(ch)) { 0 } else { font };
        let (contours, adv) = with_font(use_font, |l| {
            let k = 1.0 / l.cap;
            // Допуск разбиения кривых — 0,2 % высоты прописной.
            let (cs, adv) = l.font.glyph_contours(ch, l.cap * 0.002);
            (cs.into_iter().map(|c| c.into_iter().map(|(x, y)| Vec2::new(x * k, y * k)).collect::<Vec<Vec2>>()).collect::<Vec<_>>(), adv * k)
        });
        if !first {
            pen += spacing;
        }
        first = false;
        for c in contours {
            let c = clean_contour(c.into_iter().map(|p| Vec2::new(p.x + pen, p.y)).collect());
            if c.len() >= 3 {
                for p in &c {
                    lay.y_min = lay.y_min.min(p.y);
                    lay.y_max = lay.y_max.max(p.y);
                }
                lay.contours.push(c);
            }
        }
        pen += adv;
    }
    lay.width = pen.max(0.0);
    let lay = Arc::new(lay);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 256 {
            c.clear();
        }
        c.insert(key, lay.clone());
    });
    lay
}

/// Параметры размещения текста в эскизе.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Точка привязки (локальные координаты эскиза).
    pub pos: Vec2,
    /// Высота прописной буквы, мм.
    pub height: f32,
    /// Поворот, градусы.
    pub angle: f32,
    /// Выравнивание относительно точки: 0 — слева, 1 — по центру, 2 — справа.
    pub align: u8,
    /// Наклон букв (курсив).
    pub italic: bool,
}

/// Наклон курсива (≈ 12°).
const ITALIC_SLANT: f32 = 0.2126;

impl Placement {
    /// Преобразование точки раскладки (высота прописной = 1) в координаты эскиза.
    pub fn apply(&self, lay: &TextLayout, p: Vec2) -> Vec2 {
        let dx = match self.align {
            1 => -lay.width * 0.5,
            2 => -lay.width,
            _ => 0.0,
        };
        let mut x = p.x + dx;
        if self.italic {
            x += p.y * ITALIC_SLANT;
        }
        let (x, y) = (x * self.height, p.y * self.height);
        let (s, c) = self.angle.to_radians().sin_cos();
        Vec2::new(self.pos.x + x * c - y * s, self.pos.y + x * s + y * c)
    }

    /// Рамка текста (4 угла: низ-лево, низ-право, верх-право, верх-лево).
    pub fn frame(&self, lay: &TextLayout) -> [Vec2; 4] {
        let (y0, y1) = (lay.y_min.min(0.0), lay.y_max.max(1.0));
        let w = lay.width;
        let q = Placement { italic: false, ..*self };
        [(0.0, y0), (w, y0), (w, y1), (0.0, y1)].map(|(x, y)| {
            let x = if self.italic { x + y * ITALIC_SLANT } else { x };
            q.apply(lay, Vec2::new(x, y))
        })
    }
}

/// Контуры текста в координатах эскиза.
pub fn text_contours(text: &str, font: usize, spacing: f32, pl: &Placement) -> Vec<Vec<Vec2>> {
    if pl.height <= 0.0 || text.trim().is_empty() {
        return Vec::new();
    }
    let lay = layout(text, font, spacing);
    lay.contours.iter().map(|c| c.iter().map(|p| pl.apply(&lay, *p)).collect()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sketch::{regions_from_profiles, signed_area, triangulate_region};

    const SAMPLE: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдеёжзийклмнопрстуфхцчшщъыьэюя%&@#№?!.,";

    fn seg_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
        let o = |p: Vec2, q: Vec2, r: Vec2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
        let (d1, d2, d3, d4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
        ((d1 > 1e-9 && d2 < -1e-9) || (d1 < -1e-9 && d2 > 1e-9)) && ((d3 > 1e-9 && d4 < -1e-9) || (d3 < -1e-9 && d4 > 1e-9))
    }

    #[test]
    fn every_font_loads_and_has_cyrillic() {
        for (i, f) in TEXT_FONTS.iter().enumerate() {
            let lay = layout("Привет AlphaCad 123", i, 0.0);
            assert!(lay.contours.len() > 15, "{}: {} контуров", f.id, lay.contours.len());
            assert!(lay.width > 5.0, "{}", f.id);
            // Высота прописной нормирована к 1.
            let h = layout("H", i, 0.0);
            assert!((h.y_max - 1.0).abs() < 0.02, "{}: H y_max = {}", f.id, h.y_max);
        }
    }

    /// Контуры букв не пересекаются (ни внутри буквы, ни между соседними
    /// буквами) — иначе разбор на профили по вложенности был бы неверным.
    #[test]
    fn glyph_contours_do_not_intersect() {
        for (fi, f) in TEXT_FONTS.iter().enumerate() {
            for ch in SAMPLE.chars() {
                // Пара символов подряд — проверка и стыков соседних букв.
                let pair: String = [ch, 'o'].iter().collect();
                let lay = layout(&pair, fi, 0.0);
                let segs: Vec<(Vec2, Vec2, usize)> = lay
                    .contours
                    .iter()
                    .enumerate()
                    .flat_map(|(ci, c)| (0..c.len()).map(move |k| (c[k], c[(k + 1) % c.len()], ci)))
                    .collect();
                for i in 0..segs.len() {
                    for j in i + 1..segs.len() {
                        let (a, b, ca) = segs[i];
                        let (c, d, cb) = segs[j];
                        if ca == cb && (j == i + 1 || (b == c || a == d)) {
                            continue;
                        }
                        assert!(!seg_cross(a, b, c, d), "шрифт {}: пересечение контуров в «{pair}»", f.id);
                    }
                }
            }
        }
    }

    /// Каждая буква триангулируется полностью: площадь треугольников равна
    /// площади профиля (внешний контур минус отверстия).
    #[test]
    fn glyphs_triangulate_exactly() {
        for (fi, f) in TEXT_FONTS.iter().enumerate() {
            for ch in SAMPLE.chars() {
                let lay = layout(&ch.to_string(), fi, 0.0);
                for r in regions_from_profiles(lay.contours.clone()) {
                    let want = signed_area(&r.outer).abs() - r.holes.iter().map(|h| signed_area(h).abs()).sum::<f32>();
                    let t = triangulate_region(&r).unwrap_or_else(|| panic!("{}: «{ch}» не триангулируется", f.id));
                    let got: f32 = t.tris.iter().map(|tr| signed_area(&[t.verts[tr[0] as usize], t.verts[tr[1] as usize], t.verts[tr[2] as usize]]).abs()).sum();
                    assert!((got - want).abs() <= want * 0.01 + 1e-5, "{}: «{ch}» площадь {got} ≠ {want}", f.id);
                }
            }
        }
    }

    #[test]
    fn placement_align_rotate() {
        let lay = layout("AB", 0, 0.0);
        let pl = Placement { pos: Vec2::new(10.0, 5.0), height: 2.0, angle: 90.0, align: 1, italic: false };
        let p = pl.apply(&lay, Vec2::new(lay.width * 0.5, 0.0));
        assert!((p - Vec2::new(10.0, 5.0)).len() < 1e-4, "{p:?}");
        let top = pl.apply(&lay, Vec2::new(lay.width * 0.5, 1.0));
        assert!((top - Vec2::new(8.0, 5.0)).len() < 1e-4, "{top:?}");
    }
}
