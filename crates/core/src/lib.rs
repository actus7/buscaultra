//! # buscaultra-core
//!
//! Núcleo do BuscaUltra, um buscador de arquivos instantâneo para Windows no
//! estilo do Everything:
//!
//! - [`index`]: índice em memória (tabela plana por volume, nomes numa arena)
//! - [`mft`]: leitura direta da MFT do NTFS
//! - [`usn`]: atualização em tempo real via USN Journal
//! - [`walker`]: varredura para volumes não-NTFS / pastas extras
//! - [`query`]: linguagem de busca (compatível com o Everything)
//! - [`search`]: execução paralela, ordenação, conteúdo e duplicados
//! - [`protocol`]: IPC por named pipe entre serviço e clientes
//! - [`agents`]: registro do servidor MCP nos agentes de IA
//! - [`config`]: configuração do serviço

pub mod agents;
pub mod config;
pub mod index;
pub mod mft;
pub mod protocol;
pub mod query;
pub mod search;
#[cfg(windows)]
pub mod usn;
pub mod walker;
