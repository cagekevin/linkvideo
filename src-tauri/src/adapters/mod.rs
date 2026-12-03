//! 端口与具体适配器。P0 落时钟、fs、锁、root、日志。

pub mod clock;
pub mod fs;
pub mod host;
pub mod http;
pub mod instance;
pub mod local_http;
pub mod lock;
pub mod log;
pub mod memory;
pub mod root;
pub mod thumbs;
pub mod transfer;
pub mod window;

#[cfg(test)]
pub(crate) mod test_support;
