#![forbid(unsafe_code)]

pub mod atoms;
pub mod clients;
pub mod ewmh;
pub mod hints;
pub mod info;
pub mod keys;
pub mod locale;
pub mod manager;
pub mod outputs;
pub mod struts;

pub use manager::run;
