//! Shared pieces of Commander Wars' AIs (by Robosturm, LGPL-3.0), ported to Rust on libaw:
//! the board queries and damage estimates of `CoreAI`, the influence map, standard
//! production, the CO hooks and the Normal AI's weights. Upstream commit 3205ace.

#![no_std]
extern crate alloc;

pub mod board;
pub mod cos;
pub mod counterpoint;
pub mod influence;
pub mod ini;
pub mod production;
