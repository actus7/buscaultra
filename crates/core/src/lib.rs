//! # buscaultra-core
//!
//! Núcleo do BuscaUltra, um buscador de arquivos instantâneo para Windows:
//!
//! - [`index`]: índice em memória (tabela plana por volume, nomes numa arena)
//! - [`mft`]: leitura direta da MFT do NTFS
//! - [`usn`]: atualização em tempo real via USN Journal
//! - [`walker`]: varredura para volumes não-NTFS / pastas extras
//! - [`query`]: linguagem de busca
//! - [`search`]: execução paralela, ordenação, conteúdo e duplicados
//! - [`space`]: uso de espaço por pasta (treemap)
//! - [`protocol`]: IPC por named pipe entre serviço e clientes
//! - [`pipe`]: E/S sobreposta do named pipe, com prazo por operação
//! - [`agents`]: registro do servidor MCP nos agentes de IA
//! - [`agent_access`]: níveis de permissão das ferramentas MCP por agente
//! - [`config`]: configuração do serviço

pub mod agent_access;
pub mod agents;
pub mod config;
pub mod index;
pub mod mft;
pub mod privileged;
pub mod pipe;
pub mod protocol;
pub mod query;
pub mod search;
pub mod space;
#[cfg(windows)]
pub mod usn;
pub mod walker;
