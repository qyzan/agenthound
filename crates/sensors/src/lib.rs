//! Sensor threads that turn kernel and agent-side sources into events.
//! //! M2 fills this in. `linux-ebpf` (aya) stays behind a feature flag named by its card.

pub mod config_sensor;

pub mod canary_sensor;
pub mod capability;

pub mod package_sensor;

pub mod hooks_sensor;

pub mod net_sensor;
pub mod proc_connector;
pub mod process_sensor;
pub mod sensor_file;
pub mod sock_diag;

pub use canary_sensor::{CanaryChannel, CanarySensor, CanaryTouchEvent, CanaryWhere};
pub use capability::{Capabilities, ProcessSource, Sources};
pub use config_sensor::{
    ConfigChange, ConfigChangeEvent, ConfigDiff, ConfigLeafEvent, CredentialValue, SensorConfig,
    compute_diff, compute_hash,
};
pub use hooks_sensor::{HookDebounce, HookEvent, HookEventType, HookHealth, SensorHooks};
pub use net_sensor::NetEvent;
pub use net_sensor::NetEventType;
pub use net_sensor::SensorNet;
pub use package_sensor::{PackageDebounce, PackageEvent, PackageEventType, SensorPackage};
pub use proc_connector::{ProcConnector, ProcEventKind, ProcNotification};
pub use process_sensor::PidDebounce;
pub use process_sensor::ProcInfo;
pub use process_sensor::ProcessEvent;
pub use process_sensor::ProcessEventType;
pub use process_sensor::ProcessState;
pub use process_sensor::SensorProcess;
pub use process_sensor::{read_proc_info, read_proc_table};
pub use sensor_file::FileEvent;
pub use sensor_file::PathDebounce;
pub use sensor_file::SecretClass;
pub use sensor_file::SensorFile;
pub use sensor_file::classify_file;
pub use sensor_file::{
    CLASS_CANARY, CLASS_CLOUD, CLASS_CREDENTIALS, CLASS_ENV, CLASS_SSH, SecretReadEvent,
    SensorSecrets,
};
