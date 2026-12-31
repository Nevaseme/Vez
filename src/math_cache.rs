// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-document raster slots. Formula IDs live longer than decoded pixels.
use std::collections::{HashMap, HashSet};

pub(super) const MAX_PIXELS: usize = 4 * 1024 * 1024;
pub(super) const MAX_UNIQUE: usize = 256;

#[derive(Debug)]
pub(super) struct Cache<T> {
    items: HashMap<usize, (T, usize, u64)>,
    pub(super) pixels: usize,
    clock: u64,
    visible: HashSet<usize>,
    attempted: HashSet<usize>,
    failed: HashSet<usize>,
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            items: HashMap::new(),
            pixels: 0,
            clock: 0,
            visible: HashSet::new(),
            attempted: HashSet::new(),
            failed: HashSet::new(),
        }
    }
}
impl<T> Cache<T> {
    pub(super) fn get(&self, id: usize) -> Option<&T> {
        Some(&self.items.get(&id)?.0)
    }
    pub(super) fn fits(&self, pixels: usize) -> bool {
        self.items.len() < MAX_UNIQUE && pixels <= MAX_PIXELS - self.pixels
    }
    pub(super) fn fail(&mut self, id: usize) {
        self.failed.insert(id);
    }
    pub(super) fn show(&mut self, ids: &[usize]) {
        let visible = ids.iter().copied().collect::<HashSet<_>>();
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.attempted.clear();
        for id in ids {
            if let Some((_, _, used)) = self.items.get_mut(id) {
                self.clock += 1;
                *used = self.clock;
            }
        }
    }
    pub(super) fn needed(&mut self, id: usize) -> bool {
        !self.items.contains_key(&id) && !self.failed.contains(&id) && self.attempted.insert(id)
    }
    pub(super) fn is_visible(&self, id: usize) -> bool {
        self.visible.contains(&id)
    }
    pub(super) fn insert(
        &mut self,
        id: usize,
        value: T,
        pixels: usize,
        mut release: impl FnMut(T),
    ) {
        if pixels > MAX_PIXELS || self.items.contains_key(&id) {
            return;
        }
        while !self.fits(pixels) {
            let Some((&old, _)) = self
                .items
                .iter()
                .filter(|(id, _)| !self.visible.contains(id))
                .min_by_key(|(_, (_, _, clock))| *clock)
            else {
                return;
            };
            let (evicted, size, _) = self.items.remove(&old).unwrap();
            self.pixels -= size;
            release(evicted);
        }
        self.clock += 1;
        self.pixels += pixels;
        self.items.insert(id, (value, pixels, self.clock));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrolling_keeps_visible_and_recent_formulas() {
        let mut cache = Cache::default();
        let mut dropped = Vec::new();
        let size = MAX_PIXELS / 4;
        for id in 0..4 {
            cache.insert(id, id, size, |_| panic!());
        }
        cache.show(&[0]);
        cache.show(&[2, 4]);
        assert!(cache.needed(4));
        cache.insert(4, 4, size, |id| dropped.push(id));
        assert_eq!(dropped, vec![1]);
        assert_eq!(cache.pixels, MAX_PIXELS);
        assert_eq!(cache.get(2), Some(&2));
        cache.show(&[0, 2, 3, 4, 5]);
        assert!(cache.needed(5));
        cache.insert(5, 5, size, |_| panic!());
        assert!(!cache.needed(5));
        cache.show(&[5]);
        assert!(cache.needed(5));
        cache.insert(5, 5, size, |id| dropped.push(id));
        assert_eq!(cache.get(5), Some(&5));
        assert_eq!(cache.pixels, MAX_PIXELS);
    }
    #[test]
    fn bounded_slots_and_failed_formulas_do_not_spin() {
        let mut cache = Cache::default();
        for id in 0..=MAX_UNIQUE {
            cache.insert(id, id, 1, |_| {});
        }
        assert_eq!(cache.pixels, MAX_UNIQUE);
        assert!(cache.get(0).is_none());
        cache.fail(0);
        cache.show(&[0]);
        assert!(!cache.needed(0));
        cache.insert(0, 0, MAX_PIXELS + 1, |_| panic!());
        assert_eq!(cache.pixels, MAX_UNIQUE);
    }
}
