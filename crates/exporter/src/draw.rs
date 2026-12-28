//! Draws annotations into the pixels of an image, and cuts away what is outside its crop. The
//! same code makes the images on screen and those in a bundle, so that they are alike.

use std::sync::LazyLock;

use demonstral_model::{Annotations, Area, Mark, Spot};
use demonstral_storage::Pixels;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};
use ttf_parser::{Face, OutlineBuilder};

/// The brand's Signal, Paper and Ink. A test compares them with its tokens.
const LINE: [u8; 3] = [0xFF, 0x5B, 0x35];
const EDGE: [u8; 3] = [0xF5, 0xF1, 0xE8];
const TEXT: [u8; 3] = [0x16, 0x17, 0x16];

// All in points on the recorded screen.
const LINE_WIDTH: f32 = 3.;
/// Of the light line on either side, which makes the other one stand out on any image.
const EDGE_WIDTH: f32 = 1.;
const HEAD: f32 = 14.;
const TEXT_SIZE: f32 = 14.;
const LINE_HEIGHT: f32 = 20.;
const PADDING: (f32, f32) = (8., 4.);
/// Longer lines of a label are wrapped.
const WIDEST_TEXT: f32 = 280.;

static FONT: LazyLock<Face> = LazyLock::new(|| {
    let file = include_bytes!("../../../brand/typography/Inter_400Regular.ttf");
    Face::parse(file, 0).expect("the font of the brand is readable")
});

/// The part of an image of this size that is exported. `None` if that would be nothing.
pub fn visible_area((width, height): (u32, u32), annotations: &Annotations) -> Option<Area> {
    let all = Area {
        x: 0,
        y: 0,
        width,
        height,
    };
    annotations.crop.unwrap_or(all).within(&all)
}

/// Where the box of a label is. It is moved and wrapped to be inside the visible part of the
/// image. `scale` is in pixels per point.
pub fn label_area(at: Spot, text: &str, visible: Area, scale: f64) -> Area {
    Label::new(at, text, visible, usable(scale)).area
}

/// Whether the visible part of the image has room for all of a label. Otherwise some of its text is
/// cut off.
pub fn label_fits(text: &str, visible: Area, scale: f64) -> bool {
    let at = Spot { x: 0, y: 0 };
    text.trim().is_empty() || Label::new(at, text, visible, usable(scale)).is_complete
}

/// The letters of a text that a label cannot show. A box is drawn for each.
pub fn unknown_letters(text: &str) -> Vec<char> {
    let is_unknown = |letter: &char| !letter.is_whitespace() && FONT.glyph_index(*letter).is_none();
    let mut letters: Vec<_> = text.chars().filter(is_unknown).collect();
    letters.dedup();
    letters
}

/// The image with its annotations. Of a cropped one, only what is inside the crop is returned,
/// unless `is_whole`. `None` if nothing is inside. Can take a while.
pub fn annotate(
    mut image: Pixels,
    annotations: &Annotations,
    scale: f64,
    is_whole: bool,
) -> Option<Pixels> {
    let visible = visible_area((image.width, image.height), annotations)?;
    if !annotations.marks.is_empty() {
        let mut layer = Pixmap::new(image.width, image.height)?;
        for mark in &annotations.marks {
            draw(&mut layer, mark, visible, usable(scale));
        }
        cover(&mut image.rgba, &layer);
    }
    Some(if is_whole { image } else { cut(image, visible) })
}

/// Only a damaged recording has another one.
fn usable(scale: f64) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.5, 8.) as f32
    } else {
        1.
    }
}

/// Only the pixels in this area, which is inside the image.
fn cut(image: Pixels, area: Area) -> Pixels {
    if (area.width, area.height) == (image.width, image.height) {
        return image;
    }
    let rows = image.rgba.chunks_exact(image.width as usize * 4);
    let (left, right) = (area.x as usize * 4, area.right() as usize * 4);
    Pixels {
        width: area.width,
        height: area.height,
        rgba: rows
            .skip(area.y as usize)
            .take(area.height as usize)
            .flat_map(|row| &row[left..right])
            .copied()
            .collect(),
    }
}

/// Puts the layer over an image whose colours are not multiplied by their alpha.
fn cover(rgba: &mut [u8], layer: &Pixmap) {
    let pixels = rgba.as_chunks_mut::<4>().0.iter_mut();
    for (below, above) in pixels.zip(layer.pixels()) {
        let alpha = u32::from(above.alpha());
        if alpha == 0 {
            continue;
        }
        let colours = [above.red(), above.green(), above.blue()];
        // Both in 255ths of 255ths.
        let rest = u32::from(below[3]) * (255 - alpha);
        let total = alpha * 255 + rest;
        for (below, above) in below.iter_mut().zip(colours) {
            let sum = u32::from(above) * 255 * 255 + u32::from(*below) * rest;
            *below = ((sum + total / 2) / total).min(255) as u8;
        }
        below[3] = ((total + 127) / 255) as u8;
    }
}

fn draw(layer: &mut Pixmap, mark: &Mark, visible: Area, scale: f32) {
    match mark {
        Mark::Highlight(area) => {
            if let Some(path) = outline(*area, visible, scale) {
                trace(layer, &path, None, scale);
            }
        }
        Mark::Arrow { from, to } => {
            if let Some((line, head)) = arrow(*from, *to, scale) {
                trace(layer, &line, Some(&head), scale);
            }
        }
        Mark::Label { text, .. } if text.trim().is_empty() => {}
        Mark::Label { at, text } => Label::new(*at, text, visible, scale).draw(layer),
    }
}

fn paint([red, green, blue]: [u8; 3]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(red, green, blue, 255));
    paint
}

fn fill(layer: &mut Pixmap, path: &Path, colour: [u8; 3]) {
    let (paint, all) = (paint(colour), Transform::identity());
    layer.fill_path(path, &paint, FillRule::Winding, all, None);
}

/// Draws a line, and a solid shape at its end, with a light edge around both.
fn trace(layer: &mut Pixmap, line: &Path, head: Option<&Path>, scale: f32) {
    let stroke = |width: f32| Stroke {
        width: width * scale,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let all = Transform::identity();
    let edge = stroke(LINE_WIDTH + 2. * EDGE_WIDTH);
    layer.stroke_path(line, &paint(EDGE), &edge, all, None);
    if let Some(head) = head {
        layer.stroke_path(head, &paint(EDGE), &stroke(2. * EDGE_WIDTH), all, None);
    }
    layer.stroke_path(line, &paint(LINE), &stroke(LINE_WIDTH), all, None);
    if let Some(head) = head {
        fill(layer, head, LINE);
    }
}

/// Around the area, so that it covers nothing of it, unless that is at the edge of what is
/// visible.
fn outline(area: Area, visible: Area, scale: f32) -> Option<Path> {
    let half = (LINE_WIDTH / 2. + EDGE_WIDTH) * scale;
    let between = |place: f32, start: u32, end: u32| {
        let (start, end) = (start as f32 + half, end as f32 - half);
        place.clamp(start.min(end), end.max(start))
    };
    // What is outside is not drawn anyway, but must not be moved into view.
    let area = area.within(&visible)?;
    let rect = Rect::from_ltrb(
        between(area.x as f32 - half, visible.x, visible.right()),
        between(area.y as f32 - half, visible.y, visible.bottom()),
        between(area.right() as f32 + half, visible.x, visible.right()),
        between(area.bottom() as f32 + half, visible.y, visible.bottom()),
    )?;
    Some(PathBuilder::from_rect(rect))
}

/// The line and the head of an arrow, whose tip is exactly at its end. `None` if it has no
/// direction.
fn arrow(from: Spot, to: Spot, scale: f32) -> Option<(Path, Path)> {
    let (from, to) = ((from.x as f32, from.y as f32), (to.x as f32, to.y as f32));
    let (across, down) = (to.0 - from.0, to.1 - from.1);
    let length = across.hypot(down);
    if length < 1. {
        return None;
    }
    let (across, down) = (across / length, down / length);
    let head = (HEAD * scale).min(length);
    let base = (to.0 - across * head, to.1 - down * head);
    let half = head / 2.;

    let mut line = PathBuilder::new();
    line.move_to(from.0, from.1);
    line.line_to(base.0, base.1);
    // A short one is only a head, and still needs a line that can be drawn.
    if length <= head {
        line.line_to(base.0 + across, base.1 + down);
    }
    let mut shape = PathBuilder::new();
    shape.move_to(to.0, to.1);
    shape.line_to(base.0 - down * half, base.1 + across * half);
    shape.line_to(base.0 + down * half, base.1 - across * half);
    shape.close();
    Some((line.finish()?, shape.finish()?))
}

/// A text on a box, laid out.
struct Label {
    area: Area,
    lines: Vec<String>,
    scale: f32,
    /// Whether all of the text is inside the area.
    is_complete: bool,
}

impl Label {
    fn new(at: Spot, text: &str, visible: Area, scale: f32) -> Self {
        let room = visible.width as f32 - 2. * PADDING.0 * scale;
        let widest = room.min(WIDEST_TEXT * scale);
        let fits = |line: &str| width(line) * scale <= widest;
        let lines = wrap(text, fits);
        let needed = lines.len() as f32 * LINE_HEIGHT + 2. * PADDING.1;
        // A line can be too wide only if not even one letter fits.
        let is_complete =
            lines.iter().all(|line| fits(line)) && (needed * scale).ceil() <= visible.height as f32;
        let text = lines.iter().map(|line| width(line)).fold(0., f32::max);
        let whole = |points: f32, most: u32| ((points * scale).ceil() as u32).clamp(1, most);
        let width = whole(text + 2. * PADDING.0, visible.width);
        let height = whole(needed, visible.height);
        Self {
            area: Area {
                x: at.x.clamp(visible.x, visible.right() - width),
                y: at.y.clamp(visible.y, visible.bottom() - height),
                width,
                height,
            },
            lines,
            scale,
            is_complete,
        }
    }

    fn draw(&self, layer: &mut Pixmap) {
        let Area {
            x,
            y,
            width,
            height,
        } = self.area;
        let (x, y) = (x as f32, y as f32);
        let edge = EDGE_WIDTH * self.scale;
        let boxes = [
            (EDGE, Rect::from_xywh(x, y, width as f32, height as f32)),
            (
                LINE,
                Rect::from_ltrb(
                    x + edge,
                    y + edge,
                    x + width as f32 - edge,
                    y + height as f32 - edge,
                ),
            ),
        ];
        for (colour, rect) in boxes {
            if let Some(rect) = rect {
                fill(layer, &PathBuilder::from_rect(rect), colour);
            }
        }
        let unit = self.scale * TEXT_SIZE / f32::from(FONT.units_per_em());
        let (up, down) = (f32::from(FONT.ascender()), f32::from(FONT.descender()));
        // From the top of a line to where its letters stand, which centres them in it.
        let base = (LINE_HEIGHT * self.scale + (up + down) * unit) / 2.;
        for (index, line) in self.lines.iter().enumerate() {
            let mut outline = Outline {
                path: PathBuilder::new(),
                x: x + PADDING.0 * self.scale,
                y: y + (PADDING.1 + index as f32 * LINE_HEIGHT) * self.scale + base,
                unit,
            };
            for letter in line.chars() {
                let glyph = FONT.glyph_index(letter).unwrap_or_default();
                FONT.outline_glyph(glyph, &mut outline);
                outline.x += advance(letter) * self.scale;
            }
            if let Some(path) = outline.path.finish() {
                fill(layer, &path, TEXT);
            }
        }
    }
}

/// Of a letter, in points.
fn advance(letter: char) -> f32 {
    let glyph = FONT.glyph_index(letter).unwrap_or_default();
    let advance = FONT.glyph_hor_advance(glyph).unwrap_or_default();
    f32::from(advance) * TEXT_SIZE / f32::from(FONT.units_per_em())
}

/// Of a line of text, in points.
fn width(line: &str) -> f32 {
    line.chars().map(advance).sum()
}

/// Breaks a text into lines between words, or inside one that does not fit on a line. There is at
/// least one line.
fn wrap(text: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let longer = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if fits(&longer) {
            line = longer;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for letter in word.chars() {
            line.push(letter);
            if !fits(&line) && line.chars().count() > 1 {
                line.pop();
                lines.push(std::mem::replace(&mut line, letter.into()));
            }
        }
    }
    lines.push(line);
    lines
}

/// Letters as a path, with the y axis pointing down as in an image.
struct Outline {
    path: PathBuilder,
    x: f32,
    y: f32,
    unit: f32,
}

impl Outline {
    fn place(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.unit, self.y - y * self.unit)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.place(x, y);
        self.path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.place(x, y);
        self.path.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.place(x1, y1), self.place(x, y));
        self.path.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2)) = (self.place(x1, y1), self.place(x2, y2));
        let (x, y) = self.place(x, y);
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: [u8; 4] = [90, 90, 90, 255];

    fn image(width: u32, height: u32) -> Pixels {
        Pixels {
            width,
            height,
            rgba: GREY.repeat((width * height) as usize),
        }
    }

    fn area(x: u32, y: u32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn spot(x: u32, y: u32) -> Spot {
        Spot { x, y }
    }

    fn marks(marks: Vec<Mark>) -> Annotations {
        Annotations { crop: None, marks }
    }

    fn pixel(image: &Pixels, x: u32, y: u32) -> [u8; 4] {
        let start = ((y * image.width + x) * 4) as usize;
        image.rgba[start..start + 4].try_into().unwrap()
    }

    fn solid([red, green, blue]: [u8; 3]) -> [u8; 4] {
        [red, green, blue, 255]
    }

    /// The smallest area with everything that differs from the plain image.
    fn changed(image: &Pixels) -> Option<Area> {
        let all = (0..image.height).flat_map(|y| (0..image.width).map(move |x| (x, y)));
        let changed: Vec<_> = all.filter(|(x, y)| pixel(image, *x, *y) != GREY).collect();
        let (left, top) = (
            changed.iter().map(|at| at.0).min()?,
            changed.iter().map(|at| at.1).min()?,
        );
        let (right, bottom) = (
            changed.iter().map(|at| at.0).max()?,
            changed.iter().map(|at| at.1).max()?,
        );
        Some(area(left, top, right - left + 1, bottom - top + 1))
    }

    #[test]
    fn the_colours_are_those_of_the_brand() {
        let tokens = include_str!("../../../brand/design/tokens.json");
        let tokens: serde_json::Value = serde_json::from_str(tokens).unwrap();
        for (name, [red, green, blue]) in [("signal", LINE), ("paper", EDGE), ("ink", TEXT)] {
            let colour = format!("#{red:02X}{green:02X}{blue:02X}");
            assert_eq!(tokens["color"]["brand"][name], *colour, "{name}");
        }
    }

    #[test]
    fn a_highlight_is_around_its_area_at_every_scale() {
        for scale in [1, 2] {
            let target = area(40 * scale, 30 * scale, 60 * scale, 20 * scale);
            let all = marks(vec![Mark::Highlight(target)]);
            let drawn = annotate(image(200 * scale, 100 * scale), &all, scale.into(), false);
            let drawn = drawn.unwrap();
            // The light edge, the line and the light edge again.
            let around = 5 * scale;
            let expected = area(
                target.x - around,
                target.y - around,
                target.width + 2 * around,
                target.height + 2 * around,
            );
            assert_eq!(changed(&drawn), Some(expected));
            for x in target.x..target.right() {
                assert_eq!(pixel(&drawn, x, target.y), GREY);
            }
            assert_eq!(
                pixel(&drawn, target.x + 5, target.y - 2 * scale),
                solid(LINE)
            );
        }
    }

    #[test]
    fn a_highlight_of_everything_can_still_be_seen() {
        let all = marks(vec![Mark::Highlight(area(0, 0, 100, 50))]);
        let drawn = annotate(image(100, 50), &all, 1., false).unwrap();
        for (x, y) in [(50, 2), (50, 47), (2, 25), (97, 25)] {
            assert_eq!(pixel(&drawn, x, y), solid(LINE), "{x}, {y}");
        }
    }

    #[test]
    fn an_arrow_ends_at_what_it_points_at() {
        let (from, to) = (spot(20, 50), spot(120, 50));
        let drawn = annotate(
            image(200, 100),
            &marks(vec![Mark::Arrow { from, to }]),
            1.,
            false,
        );
        let drawn = drawn.unwrap();
        assert_eq!(pixel(&drawn, 60, 50), solid(LINE));
        assert_eq!(pixel(&drawn, 110, 50), solid(LINE));
        assert_eq!(pixel(&drawn, 125, 50), GREY);
        // The head is wider than the line.
        assert_eq!(pixel(&drawn, 107, 54), solid(LINE));
        assert_eq!(pixel(&drawn, 60, 54), GREY);
        // In any direction, and also if it is short or has no length.
        for (from, to) in [
            (spot(50, 50), spot(47, 52)),
            (spot(50, 90), spot(50, 10)),
            (spot(50, 50), spot(50, 50)),
        ] {
            let all = marks(vec![Mark::Arrow { from, to }]);
            let drawn = annotate(image(100, 100), &all, 2., false).unwrap();
            assert_eq!(changed(&drawn).is_some(), from != to);
        }
    }

    #[test]
    fn a_label_stays_inside_what_is_visible() {
        let text = "Choose the first free slot of the day";
        for (at, visible) in [
            (spot(10, 10), area(0, 0, 400, 100)),
            (spot(390, 95), area(0, 0, 400, 100)),
            (spot(0, 0), area(100, 20, 90, 80)),
        ] {
            let all = Annotations {
                crop: Some(visible),
                marks: vec![Mark::Label {
                    at,
                    text: text.into(),
                }],
            };
            let expected = label_area(at, text, visible, 1.);
            assert_eq!(expected.within(&visible), Some(expected));
            let drawn = annotate(image(400, 100), &all, 1., true).unwrap();
            assert_eq!(changed(&drawn), Some(expected));
            let shown = drawn.rgba.as_chunks::<4>().0;
            assert!(shown.contains(&solid(LINE)) && shown.contains(&solid(TEXT)));
        }
        assert_eq!(
            label_area(spot(10, 10), "a", area(0, 0, 400, 100), 1.).x,
            10
        );
        let blank = marks(vec![Mark::Label {
            at: spot(1, 1),
            text: " ".into(),
        }]);
        let drawn = annotate(image(400, 100), &blank, 1., false).unwrap();
        assert_eq!(changed(&drawn), None);
    }

    #[test]
    fn a_label_without_room_for_all_of_its_text_is_known() {
        // A line needs 20 points, and the box 8 more.
        for scale in [1, 2] {
            let fits = |text, width: u32, height: u32| {
                let visible = area(5, 5, width * scale, height * scale);
                label_fits(text, visible, scale.into())
            };
            assert!(fits("Here", 100, 28) && !fits("Here", 100, 27));
            let two_lines = "Choose the first free slot of the day";
            assert!(fits(two_lines, 200, 48) && !fits(two_lines, 200, 47));
            // Wrapped to a few letters on each line.
            assert!(!fits(two_lines, 40, 100));
            // Not even one letter.
            assert!(!fits("W", 20, 100));
            assert!(fits(" ", 1, 1));
        }
    }

    #[test]
    fn long_text_is_wrapped_without_losing_any() {
        let fits = |line: &str| line.chars().count() <= 5;
        assert_eq!(wrap("ab cd efghijkl m", fits), ["ab cd", "efghi", "jkl m"]);
        assert_eq!(wrap("", fits), [""]);
        // Not even one letter fits.
        assert_eq!(wrap("ab", |line| line.is_empty()), ["a", "b"]);
    }

    #[test]
    fn only_the_crop_is_left() {
        let mut whole = image(10, 8);
        for (index, pixel) in whole.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            pixel[0] = index as u8;
        }
        let all = Annotations {
            crop: Some(area(3, 2, 4, 3)),
            marks: Vec::new(),
        };
        let cropped = annotate(whole, &all, 1., false).unwrap();
        assert_eq!((cropped.width, cropped.height), (4, 3));
        let left: Vec<_> = cropped.rgba.chunks(4).map(|pixel| pixel[0]).collect();
        assert_eq!(left, [23, 24, 25, 26, 33, 34, 35, 36, 43, 44, 45, 46]);

        // Never the whole image instead of a crop that makes no sense.
        let all = Annotations {
            crop: Some(area(10, 0, 4, 3)),
            marks: Vec::new(),
        };
        assert!(annotate(image(10, 8), &all, 1., false).is_none());
    }

    #[test]
    fn annotations_are_solid_where_the_image_is_blank() {
        let blank = Pixels {
            width: 100,
            height: 50,
            rgba: vec![0; 100 * 50 * 4],
        };
        let all = marks(vec![Mark::Highlight(area(20, 20, 30, 10))]);
        let drawn = annotate(blank, &all, 1., false).unwrap();
        assert_eq!(pixel(&drawn, 30, 18), solid(LINE));
        assert_eq!(pixel(&drawn, 30, 25), [0; 4]);
    }

    #[test]
    fn letters_that_cannot_be_drawn_are_known() {
        assert!(unknown_letters("Größe: 3 × “ok” – здесь").is_empty());
        assert_eq!(unknown_letters("a日日b"), ['日']);
    }
}
