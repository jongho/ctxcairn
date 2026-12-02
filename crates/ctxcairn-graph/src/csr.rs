//! Stores rows of varying length in a single block.
//!
//! Using `Vec<Vec<_>>` for a million commits means a heap allocation per row, costing both
//! memory and time. Values are appended to one vector and only row start offsets are kept separately.

#[derive(Debug, Clone)]
pub struct Csr<T> {
    off: Vec<u32>,
    data: Vec<T>,
}

impl<T> Default for Csr<T> {
    fn default() -> Self {
        Self { off: vec![0], data: Vec::new() }
    }
}

impl<T> Csr<T> {
    pub fn with_capacity(rows: usize, values: usize) -> Self {
        let mut off = Vec::with_capacity(rows + 1);
        off.push(0);
        Self { off, data: Vec::with_capacity(values) }
    }

    pub fn push_row(&mut self, row: impl IntoIterator<Item = T>) {
        self.data.extend(row);
        self.off.push(self.data.len() as u32);
    }

    pub fn row(&self, i: usize) -> &[T] {
        &self.data[self.off[i] as usize..self.off[i + 1] as usize]
    }

    /// Keeps only the first `rows` rows.
    pub fn truncate(&mut self, rows: usize) {
        if rows < self.len() {
            self.off.truncate(rows + 1);
            self.data.truncate(self.off[rows] as usize);
        }
    }

    pub fn len(&self) -> usize {
        self.off.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Total number of stored values. Used to estimate memory size.
    pub fn values(&self) -> usize {
        self.data.len()
    }
}
