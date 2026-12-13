//! Position-only broad phase. Native template/component reads happen only nearby.
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Spatial {
    cells: BTreeMap<[i64; 3], Vec<(u32, [i64; 3])>>,
}
impl Spatial {
    pub fn new(places: impl IntoIterator<Item = (u32, [i64; 3])>) -> Self {
        let mut out = Self::default();
        for (id, p) in places {
            out.cells
                .entry(p.map(|v| v >> 32))
                .or_default()
                .push((id, p));
        }
        out
    }
    pub fn nearby(&self, p: [i64; 3]) -> Vec<u32> {
        let cell = p.map(|v| v >> 32);
        let mut out = Vec::new();
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    if let Some(items) = self.cells.get(&[cell[0] + x, cell[1] + y, cell[2] + z]) {
                        out.extend(
                            items
                                .iter()
                                .filter(|(_, at)| near(*at, p))
                                .map(|(id, _)| *id),
                        );
                    }
                }
            }
        }
        out
    }
}
fn near(a: [i64; 3], b: [i64; 3]) -> bool {
    const R: i128 = 1 << 30;
    let mut squared = 0i128;
    for (a, b) in a.into_iter().zip(b) {
        let d = a as i128 - b as i128;
        if d.abs() > R {
            return false;
        }
        squared += d * d;
    }
    squared <= R * R
}
#[cfg(test)]
mod tests {
    #[test]
    fn finds_across_cell_boundaries_including_negative_coordinates() {
        let u = 1i64 << 32;
        let s = super::Spatial::new([(1, [u - 1, 0, 0]), (2, [-1, 0, 0]), (3, [u * 5, 0, 0])]);
        assert_eq!(s.nearby([u, 0, 0]), vec![1]);
        assert_eq!(s.nearby([0, 0, 0]), vec![2]);
    }
    #[test]
    fn distant_population_does_not_reach_native_lookup_candidates() {
        let u = 1i64 << 32;
        let s = super::Spatial::new((0..16000u32).map(|i| (i, [i as i64 * u, 0, 0])));
        assert_eq!(s.nearby([u * 8000, 0, 0]), vec![8000]);
        assert!(!super::near([i64::MIN; 3], [i64::MAX; 3]));
    }
}
