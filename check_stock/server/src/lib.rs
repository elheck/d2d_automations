//! Web backend of the MTG stock checker.
//!
//! Serves the JSON API and the web UI on the home LAN. All
//! logic and data access come from [`check_stock_core`]; this crate adds the
//! HTTP layer, the server's own tables and the admin commands.
//!
//! Safety rules that hold for every route:
//! - Binds to `127.0.0.1` unless the address is configured explicitly.
//! - Only requests for an allowed host name are answered (DNS-rebinding
//!   protection, [`config::HostAllowlist`]).
//! - Error responses never contain internal details; panics become a plain
//!   500. Every response carries strict security headers.
//! - One process per data folder ([`data_dir::DataDirLock`]).

pub mod admin;
pub mod api;
pub mod app;
pub mod audit;
pub mod bins;
pub mod bulk;
pub mod cards;
pub mod cli;
pub mod client_ip;
pub mod config;
pub mod data_dir;
pub mod db;
pub mod discards;
pub mod http;
pub mod import;
pub mod inventory_import;
pub mod jobs;
pub mod market;
pub mod migrations;
pub mod password;
pub mod permissions;
pub mod picking;
pub mod precon;
pub mod probe;
pub mod rate_limit;
pub mod repricing;
pub mod sealed;
pub mod sessions;
pub mod stock;
pub mod user_settings;
pub mod users;
pub mod visits;
pub mod web;
