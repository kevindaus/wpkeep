// The commands the interface may call. `build.rs` includes this file too, so
// it can hold nothing but this list.
pub const COMMAND_NAMES: &[&str] = &[
    "app_info",
    "vault_status",
    "vault_unlock",
    "site_list",
    "site_add",
    "site_update",
    "site_pause",
    "site_remove",
    "profile_add",
    "profile_update",
    "profile_remove",
    "profile_test",
    "credential_set",
    "credential_delete",
    "operation_run",
    "operation_cancel",
    "update_check",
    "update_install",
];
