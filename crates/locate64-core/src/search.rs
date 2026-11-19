use crate::hit::Hit;
use crate::index::Index;
use crate::query::Query;

impl Index {
    /// Evaluates a Query, returning Hits in path order.
    pub fn search(&self, query: &Query) -> Vec<Hit> {
        (0..self.len())
            .filter(|&i| query.matches(self.kind(i), self.name(i)))
            .map(|i| Hit::new(self.entry(i)))
            .collect()
    }
}
