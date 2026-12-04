//! Lo que toca el mundo: la API HTTP (`http`, con sus errores en `problem`), PostgreSQL
//! (`postgres`), Kafka (`kafka`) y la consola (`cli`).

pub mod cli;
pub mod http;
pub mod kafka;
pub mod postgres;
pub mod problem;
