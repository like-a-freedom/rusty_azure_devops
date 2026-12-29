use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::dto::{RelationDto, RelationsFormat, WorkItemId};

// ---------------------------------------------------------------------------
// GetStatusParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct GetStatusParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Include token presence, base URL, and default project.
    pub show_secrets: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Include project names. The project count is always returned.
    pub include_projects: Option<bool>,
}

// ---------------------------------------------------------------------------
// ListProjectsParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct ListProjectsParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Number of projects to skip. Defaults to 0.
    pub offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Maximum projects to return. Omit to return the remaining projects.
    pub limit: Option<usize>,
}

// ---------------------------------------------------------------------------
// CreateWorkItemParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkItemParams {
    /// Target project name.
    pub project: String,
    #[serde(rename = "type")]
    /// Work item type in that project, such as Task or Bug.
    pub wi_type: String,
    /// Field values keyed by reference name. Include System.Title. Send System.Description as HTML.
    #[schemars(extend("required" = ["System.Title"], "properties" = {"System.Title":{"type":"string"}}))]
    pub fields: super::dto::WorkItemFields,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Relations to add when creating the work item.
    pub relations: Option<Vec<RelationDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Comments to post after the work item is created.
    pub comments: Option<Vec<super::dto::CommentDto>>,
}

// ---------------------------------------------------------------------------
// UpdateWorkItemParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[schemars(example = update_work_item_params_example())]
#[serde(deny_unknown_fields)]
#[schemars(extend("anyOf" = [
    {"required":["patch"],"properties":{"patch":{"type":"array"}}},
    {"required":["tags"],"properties":{"tags":{"type":"string"}}}
]))]
pub struct UpdateWorkItemParams {
    /// Work item ID.
    pub id: WorkItemId,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// JSON Patch array. Use paths such as /fields/System.State or /relations/-. Takes precedence over tags.
    #[schemars(with = "Option<Vec<serde_json::Map<String, serde_json::Value>>>")]
    pub patch: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Replacement tags as a semicolon-separated string. Omit patch to use this option.
    pub tags: Option<String>,
    /// Revision read from the work item. The update fails if it has changed.
    pub expected_rev: Option<u64>,
}

#[allow(dead_code)]
fn update_work_item_params_example() -> UpdateWorkItemParams {
    UpdateWorkItemParams {
        id: WorkItemId::Int(100),
        patch: Some(serde_json::json!([
            {
                "op": "add",
                "path": "/relations/-",
                "value": {
                    "rel": "System.LinkTypes.Related",
                    "url": "https://dev.azure.com/yourorg/_apis/wit/workItems/200"
                }
            }
        ])),
        tags: None,
        expected_rev: None,
    }
}

// ---------------------------------------------------------------------------
// ManageWorkItemLinkParams
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, JsonSchema, Clone)]
#[schemars(example = manage_work_item_link_params_example())]
#[schemars(deny_unknown_fields, transform = describe_link_comment)]
pub struct ManageWorkItemLinkParams {
    /// Relation operation. Use add or remove.
    pub action: String,
    /// ID of the work item that owns the relation.
    pub source_id: WorkItemId,
    /// Target work item ID or URL for Hyperlink and remote relations.
    pub target: WorkItemId,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Relation reference name. Defaults to System.LinkTypes.Related.
    pub link_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Optional relation attributes. Use comment for the relation comment.
    pub attributes: Option<serde_json::Value>,
}

fn describe_link_comment(schema: &mut schemars::Schema) {
    schema.ensure_object()["properties"]["comment"] = serde_json::json!({
        "type":"string", "description":"Shorthand for attributes.comment when attributes is omitted."
    });
}

impl<'de> serde::Deserialize<'de> for ManageWorkItemLinkParams {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let v = serde_json::Value::deserialize(deserializer).map_err(serde::de::Error::custom)?;
        let obj = v.as_object().ok_or_else(|| {
            serde::de::Error::custom("expected object for ManageWorkItemLinkParams")
        })?;

        if obj.contains_key("fields") && !obj.contains_key("attributes") {
            return Err(serde::de::Error::custom(
                "found top-level 'fields' in manage_work_item_link; 'fields' are used by 'update_work_item'. To add a comment to the relation, use 'comment' (string) or 'attributes' with { 'comment': '...' }. Example: {\"action\":\"add\", \"source_id\": 100, \"target\": 200, \"link_type\": \"System.LinkTypes.Related\", \"comment\": \"Linking related work item\"}",
            ));
        }

        let has_action = obj.contains_key("action");
        let has_source = obj.contains_key("source_id");
        let has_target = obj.contains_key("target");

        if has_action
            && has_source
            && has_target
            && (obj.contains_key("relationType")
                || obj.contains_key("relationtype")
                || obj.contains_key("linkType"))
            && !obj.contains_key("link_type")
        {
            return Err(serde::de::Error::custom(
                "use `link_type` (not `relationType` or `linkType`). Example: {\"action\":\"add\", \"source_id\": 100, \"target\": 200, \"link_type\": \"System.LinkTypes.Related\"}",
            ));
        }

        if !has_action || !has_source || !has_target {
            let mut hints: Vec<String> = Vec::new();
            if obj.contains_key("relationType")
                || obj.contains_key("relationtype")
                || obj.contains_key("linkType")
            {
                hints.push("use `link_type` (not `relationType` or `linkType`)".to_string());
            }
            if obj.contains_key("sourceWorkItemId") || obj.contains_key("sourceWorkItem") {
                hints.push("use `source_id` (not `sourceWorkItemId`)".to_string());
            }
            if obj.contains_key("targetWorkItemId") || obj.contains_key("targetWorkItem") {
                hints.push("use `target` (not `targetWorkItemId`)".to_string());
            }
            let mut msg = "missing required fields; expected keys: `action`, `source_id`, `target`"
                .to_string();
            if !hints.is_empty() {
                msg.push_str(". Common mistakes: ");
                msg.push_str(&hints.join(", "));
            }
            return Err(serde::de::Error::custom(msg));
        }

        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawManageWorkItemLinkParams {
            action: String,
            source_id: WorkItemId,
            target: WorkItemId,
            #[serde(default)]
            link_type: Option<String>,
            #[serde(default)]
            attributes: Option<serde_json::Value>,
            comment: Option<String>,
        }

        let raw: RawManageWorkItemLinkParams =
            serde_json::from_value(v).map_err(serde::de::Error::custom)?;
        Ok(ManageWorkItemLinkParams {
            action: raw.action,
            source_id: raw.source_id,
            target: raw.target,
            link_type: raw.link_type,
            attributes: raw.attributes.or_else(|| {
                raw.comment
                    .map(|comment| serde_json::json!({"comment": comment}))
            }),
        })
    }
}

#[allow(dead_code)]
fn manage_work_item_link_params_example() -> ManageWorkItemLinkParams {
    ManageWorkItemLinkParams {
        action: "add".to_string(),
        source_id: WorkItemId::Int(100),
        target: WorkItemId::Int(101),
        link_type: Some("System.LinkTypes.Hierarchy-Forward".to_string()),
        attributes: Some(serde_json::json!({"comment":"Linking as parent"})),
    }
}

// ---------------------------------------------------------------------------
// SearchWorkItemsParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct SearchWorkItemsParams {
    /// Project name. Uses the configured default project when omitted.
    pub project: Option<String>,
    /// WIQL query. Supply it to return matching work items.
    pub wiql: Option<String>,
    /// Include work item fields. Omit to return IDs only.
    pub details: Option<bool>,
    /// Maximum results. Defaults to 100.
    pub limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Include System.Description as Markdown in details.
    pub include_description: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Return related work item IDs (ids, default) or full URLs (urls).
    pub relations_format: Option<RelationsFormat>,
}

// ---------------------------------------------------------------------------
// GetQueryParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
#[schemars(extend("anyOf" = [
    {"required":["url"],"properties":{"url":{"type":"string"}}},
    {"required":["project","query_id"],"properties":{"project":{"type":"string"},"query_id":{"type":"string"}}}
]))]
pub struct GetQueryParams {
    /// Full saved query URL on Azure DevOps Services or Server.
    pub url: Option<String>,
    /// Project name. Required with query_id.
    pub project: Option<String>,
    /// Saved query GUID. Use with project when omitting url.
    pub query_id: Option<String>,
    /// IDs to skip. Defaults to 0. Another page exists when offset plus the number of returned IDs is below total.
    pub offset: Option<usize>,
    /// Maximum IDs in this page. Defaults to 200.
    pub limit: Option<usize>,
}

// ---------------------------------------------------------------------------
// GetWorkItemParams
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Serialize, JsonSchema, Clone)]
#[schemars(example = get_work_item_params_example())]
#[serde(deny_unknown_fields)]
pub struct GetWorkItemParams {
    /// Work item ID. Required for the request.
    #[schemars(required)]
    pub id: Option<WorkItemId>,
    /// Field reference names. Use ["*"] for all fields or omit for the default summary.
    pub fields: Option<Vec<String>>,
    #[serde(rename = "$expand")]
    /// Azure API expansion, such as relations, Comments, or All. On Azure DevOps Server, expansion takes precedence over fields. Use include_comments for Server discussion.
    pub expand: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Fetch the discussion thread.
    pub include_comments: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Include System.Description as Markdown.
    pub include_description: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Return related work item IDs (ids, default) or full URLs (urls).
    pub relations_format: Option<RelationsFormat>,
}

#[allow(dead_code)]
fn get_work_item_params_example() -> GetWorkItemParams {
    GetWorkItemParams {
        id: Some(WorkItemId::Int(100)),
        fields: None,
        expand: Some("relations".to_string()),
        include_comments: Some(false),
        include_description: Some(false),
        relations_format: Some(RelationsFormat::Ids),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manage_work_item_link_params_comment_shorthand() {
        let json = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "link_type": "System.LinkTypes.Related",
            "comment": "test comment"
        });
        let params: ManageWorkItemLinkParams = serde_json::from_value(json).unwrap();
        assert_eq!(params.action, "add");
        assert!(params.attributes.is_some());
        let attrs = params.attributes.unwrap();
        assert_eq!(attrs.get("comment").unwrap(), "test comment");
    }

    #[test]
    fn manage_work_item_link_params_with_attributes_directly() {
        let json = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "link_type": "System.LinkTypes.Related",
            "attributes": {"comment": "direct"}
        });
        let params: ManageWorkItemLinkParams = serde_json::from_value(json).unwrap();
        assert!(params.attributes.is_some());
    }

    #[test]
    fn manage_work_item_link_params_missing_fields() {
        let json = serde_json::json!({"action": "add"});
        let result = serde_json::from_value::<ManageWorkItemLinkParams>(json);
        assert!(result.is_err());
    }

    #[test]
    fn manage_work_item_link_params_fields_key_error() {
        let json = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "fields": {"System.Title": "test"}
        });
        let result = serde_json::from_value::<ManageWorkItemLinkParams>(json);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("fields"));
    }

    #[test]
    fn manage_work_item_link_params_relation_type_hint() {
        let json = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "relationType": "System.LinkTypes.Related"
        });
        let result = serde_json::from_value::<ManageWorkItemLinkParams>(json);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("link_type"));
    }

    #[test]
    fn manage_work_item_link_params_source_work_item_id_hint() {
        let json = serde_json::json!({
            "action": "add",
            "sourceWorkItemId": 100,
            "target": 200
        });
        let result = serde_json::from_value::<ManageWorkItemLinkParams>(json);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("source_id"));
    }

    #[test]
    fn manage_work_item_link_params_target_work_item_id_hint() {
        let json = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "targetWorkItemId": 200
        });
        let result = serde_json::from_value::<ManageWorkItemLinkParams>(json);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("target"));
    }

    #[test]
    fn manage_work_item_link_params_not_object() {
        let json = serde_json::json!("just a string");
        let result = serde_json::from_value::<ManageWorkItemLinkParams>(json);
        assert!(result.is_err());
    }
}
