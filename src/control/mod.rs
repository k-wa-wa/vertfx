//! 配線（グラフ）の管理と音声エンジンの制御（制御スレッドで動く）。

pub mod compile;
pub mod demo;
pub mod engine;
pub mod foot;
pub mod library;
pub mod live;
pub mod model;
pub mod normalize;
pub mod ports;
pub mod store;

pub use engine::{Engine, Shared};
pub use live::LiveOp;
pub use model::{
    Cable, CableSpec, GraphFile, GraphView, INPUT, NO_INTERFACE, NodeDesc, NodeLink, OUTPUT,
    SWITCHER, Tap,
};
pub use ports::parse_channel;
pub use store::GraphStore;
