//! The extension for VS Code, which `rlp` carries as the files of `vscode/`
//! and packs for the CLI `code` to install.

use std::io::{Cursor, Write};

use anyhow::Result;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::VERSION;

/// The extension, as `code --list-extensions` names it.
pub(super) const ID: &str = "udondan.review-loop";

/// The file in the folder of the plugins that holds the packed extension.
pub(super) const PACKAGE: &str = "vscode.vsix";

/// What to do where the CLI of VS Code isn't found.
pub(super) const NO_CLI: &str = "in VS Code, run `Shell Command: Install 'code' command in PATH` \
     from the command palette, then try again";

macro_rules! files {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../vscode/", $path)))),*]
    };
}

/// The files of the extension, by their path in it.
pub const FILES: &[(&str, &str)] = files![
    "extension.js",
    "lib/bots.js",
    "lib/cache.js",
    "lib/details.js",
    "lib/discover.js",
    "lib/ended.js",
    "lib/fresh.js",
    "lib/git.js",
    "lib/lists.js",
    "lib/open.js",
    "lib/overview.js",
    "lib/page.js",
    "lib/read.js",
    "lib/requests.js",
    "lib/sample.js",
    "lib/state.js",
    "lib/status.js",
    "lib/text.js",
    "lib/window.js",
    "media/card.js",
    "media/details.js",
    "media/icon.svg",
    "media/parts.js",
    "media/tab.svg",
    "media/view.css",
    "media/view.js",
    "package.json",
];

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="json" ContentType="application/json"/><Default Extension="js" ContentType="application/javascript"/><Default Extension="css" ContentType="text/css"/><Default Extension="svg" ContentType="image/svg+xml"/><Default Extension="vsixmanifest" ContentType="text/xml"/></Types>
"#;

/// What VS Code reads of the extension before it unpacks it.
fn manifest() -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id="review-loop" Version="{VERSION}" Publisher="udondan"/>
    <DisplayName>Review loop</DisplayName>
    <Description xml:space="preserve">Checks, findings and review bots of your pull requests</Description>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="^1.94.0"/>
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace"/>
    </Properties>
  </Metadata>
  <Installation><InstallationTarget Id="Microsoft.VisualStudio.Code"/></Installation>
  <Dependencies/>
  <Assets><Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/></Assets>
</PackageManifest>
"#
    )
}

/// The extension as a VSIX file: a ZIP archive with a manifest.
pub(super) fn package() -> Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let manifest = manifest();
    let about = [
        ("[Content_Types].xml".to_owned(), CONTENT_TYPES),
        ("extension.vsixmanifest".to_owned(), manifest.as_str()),
    ];
    let files = FILES
        .iter()
        .map(|(path, content)| (format!("extension/{path}"), *content));
    for (path, content) in about.into_iter().chain(files) {
        zip.start_file(path, options)?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::path::Path;

    use super::*;

    #[test]
    fn packs_the_extension_in_the_version_of_rlp() {
        let mut zip = zip::ZipArchive::new(Cursor::new(package().unwrap())).unwrap();
        assert_eq!(zip.len(), FILES.len() + 2);
        let mut read = |name: &str| {
            let mut text = String::new();
            let mut file = zip.by_name(name).unwrap();
            file.read_to_string(&mut text).unwrap();
            text
        };
        let about: serde_json::Value =
            serde_json::from_str(&read("extension/package.json")).unwrap();
        assert_eq!(about["version"], VERSION);
        let id = format!(
            "{}.{}",
            about["publisher"].as_str().unwrap(),
            about["name"].as_str().unwrap()
        );
        assert_eq!(id, ID);
        let manifest = read("extension.vsixmanifest");
        assert!(manifest.contains(&format!("Version=\"{VERSION}\"")));
        let engine = about["engines"]["vscode"].as_str().unwrap();
        assert!(manifest.contains(&format!("Value=\"{engine}\"")));
    }

    /// A new file of the extension can't be missed.
    #[test]
    fn carries_every_file_of_the_extension() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vscode");
        let mut found = Vec::new();
        super::super::tests::collect(&root, &root, &mut found);
        found.retain(|path| !path.starts_with("test/"));
        found.sort();
        let carried: Vec<_> = FILES.iter().map(|(path, _)| (*path).to_owned()).collect();
        assert_eq!(carried, found);
    }
}
