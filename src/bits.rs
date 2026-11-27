//! A fixed-size bit set, used for dirty-cell tracking.
//!
//! Sized once per grid; inserting, clearing and iterating never allocate.

#[derive(Clone, Debug, Default)]
pub struct BitSet {
    words: Vec<u64>,
    len: usize,
}

impl BitSet {
    pub fn new(len: usize) -> BitSet {
        BitSet { words: vec![0; len.div_ceil(64)], len }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&w| w == 0)
    }

    /// Sets bit `i`; returns true if it was clear before.
    #[inline]
    pub fn insert(&mut self, i: usize) -> bool {
        let word = &mut self.words[i >> 6];
        let mask = 1u64 << (i & 63);
        let was_clear = *word & mask == 0;
        *word |= mask;
        was_clear
    }

    #[inline]
    pub fn remove(&mut self, i: usize) {
        self.words[i >> 6] &= !(1u64 << (i & 63));
    }

    #[inline]
    pub fn contains(&self, i: usize) -> bool {
        self.words[i >> 6] & (1u64 << (i & 63)) != 0
    }

    pub fn clear(&mut self) {
        self.words.fill(0);
    }

    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// Set bits in increasing order.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(wi, &word)| {
            let mut w = word;
            std::iter::from_fn(move || {
                if w == 0 {
                    return None;
                }
                let bit = w.trailing_zeros() as usize;
                w &= w - 1;
                Some(wi * 64 + bit)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_iter_clear() {
        let mut b = BitSet::new(200);
        assert!(b.is_empty());
        assert!(b.insert(3));
        assert!(!b.insert(3));
        b.insert(64);
        b.insert(199);
        assert!(b.contains(64));
        assert_eq!(b.iter().collect::<Vec<_>>(), vec![3, 64, 199]);
        assert_eq!(b.count(), 3);
        b.remove(64);
        assert_eq!(b.iter().collect::<Vec<_>>(), vec![3, 199]);
        b.clear();
        assert!(b.is_empty());
    }
}
