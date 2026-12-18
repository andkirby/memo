//! Platform-free data: processes, deep memory states, system memory, sizes.

pub mod format;
pub mod memory;
pub mod process;
pub mod system;

pub use format::format_size;
#[allow(unused_imports)] // the Linux stub does not read deep values yet
pub use memory::{GroupDeep, GroupKey, Memory, Metric, ProcessDeep, SetMeasurement, group_key};
pub use process::{ProcessDetail, ProcessMemory};
#[allow(unused_imports)]
pub use system::{Segment, SegmentRole, SystemMemory};
