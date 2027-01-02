//! Opens what the overview names, in cmux.

use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use super::client::Cmux;

/// Opens `what`; see `Open` of the protocol of the overview.
pub(super) async fn open(cmux: &Cmux, what: &Value) -> Result<()> {
    let text = |name: &str| what[name].as_str().unwrap_or_default();
    match text("what") {
        "page" => cmux.browse(text("url")).await,
        "file" => cmux.open_file(text("path")).await,
        "tree" => cmux.open_folder(Path::new(text("path"))).await,
        "session" => {
            // The terminal it runs in; else, as of an agent that tells no
            // process, the workspace in its folder.
            if let Some(pid) = what["pid"].as_u64()
                && cmux.show_process(pid).await?
            {
                return Ok(());
            }
            cmux.open_folder(Path::new(text("cwd"))).await
        }
        // Sample data: there is nothing to open.
        _ => Ok(()),
    }
}
