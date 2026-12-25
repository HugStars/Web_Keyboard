//! 前端 Vite 构建产物（Vue 3 + WashUI），编译时内嵌到二进制中。

pub static INDEX_HTML: &str = include_str!("./web-dist/index.html");
pub static APP_JS: &str = include_str!("./web-dist/assets/app.js");
pub static APP_CSS: &str = include_str!("./web-dist/assets/app.css");
