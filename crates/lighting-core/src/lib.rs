//! Portable lighting algorithms. Hosts supply frame resources, bindings and optional observation.
//! WGSL fragments are embedded here; neither host needs access to the other's shader files.

pub mod bins;
pub mod daylight;
pub mod layout;
pub mod occupancy;
pub mod post;
pub mod reference;
pub mod shadow;
pub mod visibility;

pub const LIGHT: &str = include_str!("light.wgsl");
pub const VOLUMES: &str = concat!(
    include_str!("transmission.wgsl"),
    include_str!("local_lights.wgsl")
);
pub const NO_TRACE: &str = "fn observe(p: vec3<i32>, address: u32) -> u32 { return address; }\n";
pub const NO_METRICS: &str = r#"
fn on_span(count: u32) {}
fn on_eligible() {}
fn on_local_segment(origin: vec3<i32>, source: vec3<i32>) {}
fn on_local_word() {}
fn on_local_read(cell: vec3<i32>, mask: u32) {}
fn on_local_trace(transmission: vec3<f32>) {}
fn on_sun_trace() {}
fn on_sun_read() {}
"#;
