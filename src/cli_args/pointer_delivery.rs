use clap::Args;
use serde::Deserialize;

#[derive(Args, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PointerDeliveryArgs {
    #[arg(
        long = "window-id",
        value_name = "ID",
        help = "Target window ID from list-windows (required with --background-post)"
    )]
    #[serde(default)]
    pub window_id: Option<String>,
    #[arg(
        long = "background-post",
        help = "Post Win32 mouse/wheel messages directly to the target window without moving the cursor or stealing focus"
    )]
    #[serde(default)]
    pub background_post: bool,
    #[arg(
        long = "verify-visual",
        help = "Capture a 160x160 local patch before and after dispatch to report visual_delta"
    )]
    #[serde(default)]
    pub verify_visual: bool,
}
