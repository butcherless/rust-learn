//! El núcleo puro: sin E/S, sin reloj real y sin tokio. Cada actor tiene aquí su función de
//! transición; los ejecutores (actores tokio y ejecutor determinista) solo la llaman (IMP-06).

pub mod interlocking;
pub mod itinerary;
pub mod jitter;
pub mod line;
pub mod log;
pub mod post;
pub mod profile;
pub mod pzb;
pub mod radio;
pub mod rng;
pub mod rolling_stock;
pub mod signals;
pub mod slope;
pub mod train;
pub mod train_id;
pub mod units;
pub mod world;
