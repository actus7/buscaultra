//! # buscaultra-content
//!
//! Índice de conteúdo do BuscaUltra: trigramas do texto normalizado, postings
//! em Roaring bitmaps, segmentos imutáveis mapeados em memória.
//!
//! O índice só *propõe* candidatos (superconjunto); quem confirma é a leitura
//! do arquivo, com as permissões de quem buscou.
//!
//! - [`text`]: decodificação (UTF-8/UTF-16/Windows-1252) e normalização
//! - [`doc`]: elegibilidade, leitura para indexar e confirmação
//! - [`grams`]: extração de trigramas
//! - [`segment`]: formato em disco
//! - [`store`]: delta + segmentos + tombstones + junção
//! - [`plan`]: consulta E/OU de trigramas

pub mod doc;
pub mod grams;
pub mod plan;
pub mod segment;
pub mod store;
pub mod text;
