//! Integer rectangles in logical pixels.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64 && y >= self.y as f64 && x < self.right() as f64 && y < self.bottom() as f64
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let r = Rect::new(x, y, self.right().min(o.right()) - x, self.bottom().min(o.bottom()) - y);
        if r.is_empty() { Rect::default() } else { r }
    }
    pub fn shift(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn inset(&self, by: i32) -> Rect {
        Rect::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }
    /// The up to four parts of `self` that `o` does not cover.
    pub fn minus(&self, o: &Rect) -> Vec<Rect> {
        let c = self.intersect(o);
        if c.is_empty() {
            return if self.is_empty() { vec![] } else { vec![*self] };
        }
        [
            Rect::new(self.x, self.y, self.w, c.y - self.y),
            Rect::new(self.x, c.bottom(), self.w, self.bottom() - c.bottom()),
            Rect::new(self.x, c.y, c.x - self.x, c.h),
            Rect::new(c.right(), c.y, self.right() - c.right(), c.h),
        ]
        .into_iter()
        .filter(|r| !r.is_empty())
        .collect()
    }
}

/// What is left of `rects` once `cut` is taken out.
pub fn subtract(rects: Vec<Rect>, cut: &Rect) -> Vec<Rect> {
    rects.iter().flat_map(|r| r.minus(cut)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subtraction_keeps_the_area_right() {
        let a = Rect::new(0, 0, 100, 100);
        let area = |v: &[Rect]| v.iter().map(|r| r.w * r.h).sum::<i32>();
        for (cut, left) in [
            (Rect::new(20, 20, 10, 10), 9900),
            (Rect::new(-5, -5, 200, 200), 0),
            (Rect::new(200, 0, 5, 5), 10000),
            (Rect::new(50, 0, 100, 100), 5000),
            (Rect::new(0, 90, 100, 50), 9000),
        ] {
            let parts = a.minus(&cut);
            assert_eq!(area(&parts), left, "{cut:?}");
            assert!(parts.iter().all(|p| p.intersect(&cut).is_empty()));
        }
        assert!(subtract(vec![a, a.shift(100, 0)], &Rect::new(0, 0, 200, 100)).is_empty());
    }
}
