//! Embeds the Liquid Glass UI directly inside the compiled Rust library (`libym_liquid.so`).
//! Zero external web dependencies or asset extraction needed at runtime!

pub const INDEX_HTML: &str = include_str!("../../../ui/index.html");
pub const STYLES_CSS: &str = include_str!("../../../ui/styles.css");
pub const SHADER_JS: &str = include_str!("../../../ui/shader.js");
pub const APP_JS: &str = include_str!("../../../ui/app.js");
