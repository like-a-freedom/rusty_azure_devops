//! MCP adapter for immutable, version-matched Markdown. Only exact manifest
//! URIs are addressable. The CLI's filesystem override never enters this tree.

use std::{collections::BTreeMap, sync::LazyLock};

use rmcp::{
    ErrorData,
    model::{ReadResourceResult, Resource, ResourceContents, Skill, SkillResource, SkillResources},
};

use crate::skills::{frontmatter_yaml, source::embedded_files};

static TREE: include_dir::Dir<'_> = include_dir::include_dir!("$CARGO_MANIFEST_DIR/mcp-skills");
static GUIDE: LazyLock<Result<Guide, ErrorData>> = LazyLock::new(Guide::load);

pub(super) const ENTRY: &str = "skill://azure-devops/SKILL.md";
const MARKDOWN: &str = "text/markdown";

pub(super) struct Guide {
    pub manifest: Skill,
    pub resource: Resource,
    files: BTreeMap<String, String>,
}

pub(super) fn guide() -> Result<&'static Guide, ErrorData> {
    GUIDE.as_ref().map_err(Clone::clone)
}

impl Guide {
    fn load() -> Result<Self, ErrorData> {
        let invalid = || ErrorData::internal_error("invalid embedded Azure DevOps skill", None);
        let files = embedded_files(&TREE)
            .into_iter()
            .map(|(path, bytes)| {
                let text = String::from_utf8(bytes).map_err(|_| invalid())?;
                Ok((format!("skill://{path}"), text))
            })
            .collect::<Result<BTreeMap<_, _>, ErrorData>>()?;
        let entry = files.get(ENTRY).ok_or_else(invalid)?;
        let yaml = frontmatter_yaml(entry).map_err(|_| invalid())?;
        let frontmatter = serde_yaml_ng::from_str(yaml).map_err(|_| invalid())?;
        let resources = files
            .iter()
            .map(|(uri, text)| SkillResource::from_bytes(uri, text.as_bytes()))
            .collect();
        let manifest = Skill::new(ENTRY, frontmatter, SkillResources::Files(resources));
        manifest.validate().map_err(|_| invalid())?;
        let resource = Resource::new(ENTRY, manifest.name())
            .with_description(&manifest.frontmatter.description)
            .with_mime_type(MARKDOWN)
            .with_size(entry.len() as u64);
        Ok(Self {
            manifest,
            resource,
            files,
        })
    }

    pub fn read(&self, uri: &str) -> Result<ReadResourceResult, ErrorData> {
        let text = self
            .files
            .get(uri)
            .ok_or_else(|| ErrorData::resource_not_found("Unknown skill resource", None))?;
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(text, uri).with_mime_type(MARKDOWN),
        ]))
    }
}
