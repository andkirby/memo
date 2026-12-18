//! Platform-free data: processes, deep memory states, system memory, sizes.

pub mod format;
pub mod memory;
pub mod process;
pub mod system;

pub use format::format_size;
pub use memory::{GroupDeep, GroupKey, Memory, Metric, ProcessDeep, SetMeasurement, group_key};
pub use process::{ProcessDetail, ProcessMemory};
pub use system::{Segment, SegmentRole, SystemMemory};
