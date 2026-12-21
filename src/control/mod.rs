//! 配線（グラフ）とライブ構成の管理、音声エンジンの制御（制御スレッドで動く）。

pub mod compile;
pub mod engine;
pub mod live;
pub mod model;
pub mod normalize;
pub mod ports;
pub mod store;

pub use engine::{Engine, Shared};
pub use live::{ChangeEffect, ShortActionUndo};
pub use model::{
    Cable, CableSpec, GraphFile, GraphView, INPUT, LivePosition, LiveView, MidiAction,
    MidiOverride, MidiSwitch, MidiTrigger, NO_INTERFACE, NodeDesc, NodeLink, OUTPUT, SWITCHER,
    Scene, Setlist, Song, Tap,
};
pub use ports::parse_channel;
pub use store::GraphStore;
