//! Árbol binario de splits de panes y su geometría.

use serde::{Deserialize, Serialize};

use crate::model::PaneId;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(
            self.x + d,
            self.y + d,
            (self.w - 2.0 * d).max(0.0),
            (self.h - 2.0 * d).max(0.0),
        )
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// Orientación de un split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDir {
    /// Hijos lado a lado (divisor vertical).
    Horizontal,
    /// Hijos uno sobre otro (divisor horizontal).
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneTree {
    Leaf(PaneId),
    Split {
        dir: SplitDir,
        ratio: f32,
        a: Box<PaneTree>,
        b: Box<PaneTree>,
    },
}

/// Divisor entre dos hijos de un split, para dibujarlo y arrastrarlo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Divider {
    pub rect: Rect,
    pub dir: SplitDir,
    /// Camino en el árbol hasta el split (bits: 0 = a, 1 = b), con su profundidad.
    pub path: u64,
    pub depth: u8,
    /// Rect del split completo (para convertir el arrastre en ratio).
    pub parent: Rect,
}

impl PaneTree {
    pub fn leaf(id: PaneId) -> Self {
        Self::Leaf(id)
    }

    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            Self::Leaf(p) => *p == id,
            Self::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    pub fn leaves(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<PaneId>) {
        match self {
            Self::Leaf(p) => out.push(*p),
            Self::Split { a, b, .. } => {
                a.collect(out);
                b.collect(out);
            }
        }
    }

    pub fn first_leaf(&self) -> PaneId {
        match self {
            Self::Leaf(p) => *p,
            Self::Split { a, .. } => a.first_leaf(),
        }
    }

    /// Divide `target` y coloca `new` a la derecha (Horizontal) o abajo (Vertical).
    pub fn split(&mut self, target: PaneId, new: PaneId, dir: SplitDir) -> bool {
        match self {
            Self::Leaf(p) if *p == target => {
                *self = Self::Split {
                    dir,
                    ratio: 0.5,
                    a: Box::new(Self::Leaf(target)),
                    b: Box::new(Self::Leaf(new)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { a, b, .. } => a.split(target, new, dir) || b.split(target, new, dir),
        }
    }

    /// Quita un pane. Devuelve `None` si el árbol queda vacío.
    pub fn remove(self, target: PaneId) -> Option<PaneTree> {
        match self {
            Self::Leaf(p) if p == target => None,
            leaf @ Self::Leaf(_) => Some(leaf),
            Self::Split { dir, ratio, a, b } => {
                if !a.contains(target) && !b.contains(target) {
                    return Some(Self::Split { dir, ratio, a, b });
                }
                match (a.remove(target), b.remove(target)) {
                    (Some(a), Some(b)) => Some(Self::Split {
                        dir,
                        ratio,
                        a: Box::new(a),
                        b: Box::new(b),
                    }),
                    (Some(x), None) | (None, Some(x)) => Some(x),
                    (None, None) => None,
                }
            }
        }
    }

    /// Calcula el rect de cada pane dentro de `area`, dejando `gap` entre hermanos.
    pub fn layout(&self, area: Rect, gap: f32) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        self.layout_into(area, gap, &mut out);
        out
    }

    fn layout_into(&self, area: Rect, gap: f32, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Self::Leaf(p) => out.push((*p, area)),
            Self::Split { dir, ratio, a, b } => {
                let (ra, rb) = split_rect(area, *dir, *ratio, gap);
                a.layout_into(ra, gap, out);
                b.layout_into(rb, gap, out);
            }
        }
    }

    pub fn dividers(&self, area: Rect, gap: f32) -> Vec<Divider> {
        let mut out = Vec::new();
        self.dividers_into(area, gap, 0, 0, &mut out);
        out
    }

    fn dividers_into(&self, area: Rect, gap: f32, path: u64, depth: u8, out: &mut Vec<Divider>) {
        if let Self::Split { dir, ratio, a, b } = self {
            let (ra, rb) = split_rect(area, *dir, *ratio, gap);
            let rect = match dir {
                SplitDir::Horizontal => Rect::new(ra.right(), area.y, rb.x - ra.right(), area.h),
                SplitDir::Vertical => Rect::new(area.x, ra.bottom(), area.w, rb.y - ra.bottom()),
            };
            out.push(Divider {
                rect,
                dir: *dir,
                path,
                depth,
                parent: area,
            });
            if depth < 63 {
                a.dividers_into(ra, gap, path, depth + 1, out);
                b.dividers_into(rb, gap, path | (1 << depth), depth + 1, out);
            }
        }
    }

    /// Cambia el ratio del split identificado por (`path`, `depth`).
    pub fn set_ratio(&mut self, path: u64, depth: u8, new_ratio: f32) {
        let mut node = self;
        for level in 0..depth {
            match node {
                Self::Split { a, b, .. } => {
                    node = if path & (1 << level) == 0 { a } else { b };
                }
                Self::Leaf(_) => return,
            }
        }
        if let Self::Split { ratio, .. } = node {
            *ratio = new_ratio.clamp(0.1, 0.9);
        }
    }

    /// Pane vecino en una dirección, según la geometría actual.
    pub fn neighbor(&self, from: PaneId, dir: Direction, area: Rect) -> Option<PaneId> {
        let rects = self.layout(area, 0.0);
        let (_, src) = rects.iter().find(|(p, _)| *p == from)?;
        let (cx, cy) = src.center();
        let eps = 1.0;
        rects
            .iter()
            .filter(|(p, _)| *p != from)
            .filter(|(_, r)| match dir {
                Direction::Left => {
                    r.right() <= src.x + eps && overlaps(r.y, r.bottom(), src.y, src.bottom())
                }
                Direction::Right => {
                    r.x >= src.right() - eps && overlaps(r.y, r.bottom(), src.y, src.bottom())
                }
                Direction::Up => {
                    r.bottom() <= src.y + eps && overlaps(r.x, r.right(), src.x, src.right())
                }
                Direction::Down => {
                    r.y >= src.bottom() - eps && overlaps(r.x, r.right(), src.x, src.right())
                }
            })
            .min_by(|(_, a), (_, b)| {
                let da = dist(a.center(), (cx, cy));
                let db = dist(b.center(), (cx, cy));
                da.total_cmp(&db)
            })
            .map(|(p, _)| *p)
    }
}

fn overlaps(a0: f32, a1: f32, b0: f32, b1: f32) -> bool {
    a0 < b1 && b0 < a1
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

fn split_rect(area: Rect, dir: SplitDir, ratio: f32, gap: f32) -> (Rect, Rect) {
    match dir {
        SplitDir::Horizontal => {
            let avail = (area.w - gap).max(0.0);
            let wa = (avail * ratio).round();
            (
                Rect::new(area.x, area.y, wa, area.h),
                Rect::new(area.x + wa + gap, area.y, avail - wa, area.h),
            )
        }
        SplitDir::Vertical => {
            let avail = (area.h - gap).max(0.0);
            let ha = (avail * ratio).round();
            (
                Rect::new(area.x, area.y, area.w, ha),
                Rect::new(area.x, area.y + ha + gap, area.w, avail - ha),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: u64) -> PaneId {
        PaneId(n)
    }

    #[test]
    fn split_and_remove() {
        let mut t = PaneTree::leaf(p(1));
        assert!(t.split(p(1), p(2), SplitDir::Horizontal));
        assert!(t.split(p(2), p(3), SplitDir::Vertical));
        assert_eq!(t.leaves(), vec![p(1), p(2), p(3)]);
        let t = t.remove(p(2)).unwrap();
        assert_eq!(t.leaves(), vec![p(1), p(3)]);
        let t = t.remove(p(1)).unwrap();
        assert_eq!(t, PaneTree::Leaf(p(3)));
        assert!(t.remove(p(3)).is_none());
    }

    #[test]
    fn layout_and_neighbors() {
        let mut t = PaneTree::leaf(p(1));
        t.split(p(1), p(2), SplitDir::Horizontal);
        t.split(p(2), p(3), SplitDir::Vertical);
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let rects = t.layout(area, 0.0);
        assert_eq!(rects[0].1, Rect::new(0.0, 0.0, 50.0, 100.0));
        assert_eq!(rects[1].1, Rect::new(50.0, 0.0, 50.0, 50.0));
        assert_eq!(rects[2].1, Rect::new(50.0, 50.0, 50.0, 50.0));
        assert_eq!(t.neighbor(p(1), Direction::Right, area), Some(p(2)));
        assert_eq!(t.neighbor(p(2), Direction::Down, area), Some(p(3)));
        assert_eq!(t.neighbor(p(3), Direction::Left, area), Some(p(1)));
        assert_eq!(t.neighbor(p(1), Direction::Left, area), None);
    }

    #[test]
    fn ratio_and_dividers() {
        let mut t = PaneTree::leaf(p(1));
        t.split(p(1), p(2), SplitDir::Horizontal);
        t.split(p(2), p(3), SplitDir::Vertical);
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let d = t.dividers(area, 2.0);
        assert_eq!(d.len(), 2);
        t.set_ratio(d[1].path, d[1].depth, 0.25);
        let rects = t.layout(area, 0.0);
        assert_eq!(rects[1].1.h, 25.0);
    }

    #[test]
    fn serde_roundtrip() {
        let mut t = PaneTree::leaf(p(1));
        t.split(p(1), p(2), SplitDir::Vertical);
        let s = serde_json::to_string(&t).unwrap();
        let back: PaneTree = serde_json::from_str(&s).unwrap();
        assert_eq!(t, back);
    }
}
