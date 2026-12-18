//! Row ordering shared by the CLI and the TUI.

use super::AppGroup;
use crate::model::ProcessMemory;
use std::cmp::Ordering;

/// `Physical` sorts by RSS. `Total` (CLI `--sort total`) and `Swapped` sort
/// by deep values; rows without a value (pending or unavailable) come last in
/// either direction. Partial groups sort by their lower bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Physical,
    Swapped,
    Total,
}

fn directed(order: Ordering, descending: bool) -> Ordering {
    if descending { order.reverse() } else { order }
}

fn known_first(a: Option<u64>, b: Option<u64>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => directed(a.cmp(&b), descending),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

impl SortColumn {
    pub fn compare_groups(self, a: &AppGroup, b: &AppGroup, descending: bool) -> Ordering {
        match self {
            Self::Name => directed(a.name.cmp(&b.name), descending),
            Self::Physical => directed(a.total_rss.cmp(&b.total_rss), descending),
            Self::Swapped => known_first(a.swapped(), b.swapped(), descending),
            Self::Total => known_first(a.total(), b.total(), descending),
        }
        // Equal or missing values (e.g. before the deep scan ends) keep RSS order.
        .then_with(|| b.total_rss.cmp(&a.total_rss))
        .then_with(|| a.name.cmp(&b.name))
    }

    pub fn compare_processes(
        self,
        a: &ProcessMemory,
        b: &ProcessMemory,
        descending: bool,
    ) -> Ordering {
        match self {
            Self::Name => directed(a.name.cmp(&b.name), descending),
            Self::Physical => directed(a.rss.cmp(&b.rss), descending),
            Self::Swapped => known_first(a.swapped(), b.swapped(), descending),
            Self::Total => known_first(a.total(), b.total(), descending),
        }
        .then_with(|| b.rss.cmp(&a.rss))
    }
}
