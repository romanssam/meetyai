#[cfg(windows)]
pub mod device;
#[cfg(windows)]
pub mod hotkeys;
pub mod knowledge;
#[cfg(windows)]
pub mod normalize;
pub mod ring;
#[cfg(windows)]
pub mod selection;
pub mod speech;

pub const SAMPLE_RATE: u32 = 8_000;
#[cfg(windows)]
const RATE: i32 = SAMPLE_RATE as i32;
