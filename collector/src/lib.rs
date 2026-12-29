pub mod diagnostic;
pub type Metrics = std::collections::BTreeMap<&'static str, f64>;
pub mod frames;
#[cfg(any(windows, test))]
pub mod live;

#[cfg(any(windows, test))]
mod steam;
