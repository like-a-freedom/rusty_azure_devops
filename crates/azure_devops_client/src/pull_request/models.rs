#![allow(dead_code)]
//! Wire-facing records for the pull request adapter. Endpoint DTOs stay
//! private to the client crate; the operations layer consumes these records.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IdentityRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub unique_name: Option<String>,
    #[serde(default)]
    pub descriptor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub project: Option<ProjectRef>,
    #[serde(default)]
    pub web_url: Option<String>,
    #[serde(default)]
    pub remote_url: Option<String>,
    #[serde(default)]
    pub is_fork: Option<bool>,
    #[serde(default)]
    pub size: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub web_url: Option<String>,
    #[serde(default)]
    pub remote_url: Option<String>,
    #[serde(default)]
    pub project: ProjectRef,
    #[serde(default)]
    pub is_fork: Option<bool>,
    #[serde(default)]
    pub size: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RefRecord {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub object_id: String,
    #[serde(default)]
    pub peeled: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommitRef {
    #[serde(default)]
    pub commit_id: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompletionOptionsRecord {
    #[serde(default)]
    pub merge_strategy: Option<String>,
    #[serde(default)]
    pub merge_commit_message: Option<String>,
    #[serde(default)]
    pub delete_source_branch: Option<bool>,
    #[serde(default)]
    pub transition_work_items: Option<bool>,
    #[serde(default)]
    pub bypass_policy: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ForkSourceRecord {
    #[serde(default)]
    pub repository: Option<RepositoryRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRecord {
    #[serde(default)]
    pub pull_request_id: i64,
    #[serde(default)]
    pub repository: Option<RepositoryRef>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_draft: Option<bool>,
    #[serde(default)]
    pub source_ref_name: Option<String>,
    #[serde(default)]
    pub target_ref_name: Option<String>,
    #[serde(default)]
    pub merge_status: Option<String>,
    #[serde(default)]
    pub created_by: Option<IdentityRef>,
    #[serde(default)]
    pub creation_date: Option<String>,
    #[serde(default)]
    pub closed_date: Option<String>,
    #[serde(default)]
    pub closed_by: Option<IdentityRef>,
    #[serde(default)]
    pub merged_date: Option<String>,
    #[serde(default)]
    pub merged_by: Option<IdentityRef>,
    #[serde(default)]
    pub last_merge_source_commit: Option<CommitRef>,
    #[serde(default)]
    pub last_merge_target_commit: Option<CommitRef>,
    #[serde(default)]
    pub last_merge_commit: Option<CommitRef>,
    #[serde(default)]
    pub merge_id: Option<String>,
    #[serde(default)]
    pub reviewers: Vec<ReviewerRecord>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub auto_complete_set_by: Option<IdentityRef>,
    #[serde(default)]
    pub completion_options: Option<CompletionOptionsRecord>,
    #[serde(default)]
    pub fork_source: Option<ForkSourceRecord>,
    #[serde(default)]
    pub merge_options: Option<serde_json::Value>,
    #[serde(default)]
    pub supports_iterations: Option<bool>,
    #[serde(default)]
    pub artifact_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPosition {
    #[serde(default)]
    pub line: i64,
    #[serde(default)]
    pub offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadContextRecord {
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub left_file_start: Option<ThreadPosition>,
    #[serde(default)]
    pub left_file_end: Option<ThreadPosition>,
    #[serde(default)]
    pub right_file_start: Option<ThreadPosition>,
    #[serde(default)]
    pub right_file_end: Option<ThreadPosition>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommentRecord {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub parent_comment_id: i64,
    #[serde(default)]
    pub author: Option<IdentityRef>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub comment_type: Option<String>,
    #[serde(default)]
    pub published_date: Option<String>,
    #[serde(default)]
    pub last_updated_date: Option<String>,
    #[serde(default)]
    pub last_content_updated_date: Option<String>,
    #[serde(default)]
    pub is_deleted: Option<bool>,
    #[serde(default)]
    pub deleted_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IterationContextRecord {
    #[serde(default)]
    pub first_comparing_iteration: Option<i64>,
    #[serde(default)]
    pub second_comparing_iteration: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestThreadContextRecord {
    #[serde(default)]
    pub change_tracking_id: Option<i64>,
    #[serde(default)]
    pub iteration_context: Option<IterationContextRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadRecord {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub comments: Vec<CommentRecord>,
    #[serde(default)]
    pub thread_context: Option<ThreadContextRecord>,
    #[serde(default)]
    pub pull_request_thread_context: Option<PullRequestThreadContextRecord>,
    #[serde(default)]
    pub last_updated_date: Option<String>,
    #[serde(default)]
    pub is_deleted: Option<bool>,
    #[serde(default)]
    pub published_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitUserDate {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommitRecord {
    #[serde(default)]
    pub commit_id: String,
    #[serde(default)]
    pub author: Option<GitUserDate>,
    #[serde(default)]
    pub committer: Option<GitUserDate>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IterationRecord {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub source_ref_commit: Option<CommitRef>,
    #[serde(default)]
    pub target_ref_commit: Option<CommitRef>,
    #[serde(default)]
    pub common_ref_commit: Option<CommitRef>,
    #[serde(default)]
    pub created_date: Option<String>,
    #[serde(default)]
    pub updated_date: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitItemRecord {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub object_id: Option<String>,
    #[serde(default)]
    pub original_object_id: Option<String>,
    #[serde(default)]
    pub git_object_type: Option<String>,
    #[serde(default)]
    pub is_folder: Option<bool>,
}

/// One change entry of an iteration comparison.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangeEntryRecord {
    #[serde(default)]
    pub change_tracking_id: Option<i64>,
    #[serde(default)]
    pub change_id: Option<i64>,
    #[serde(default)]
    pub change_type: Option<String>,
    #[serde(default)]
    pub item: Option<GitItemRecord>,
    #[serde(default)]
    pub original_path: Option<String>,
    #[serde(default)]
    pub source_server_item: Option<String>,
    #[serde(default)]
    pub target_server_item: Option<String>,
    #[serde(default)]
    pub original_object_id: Option<String>,
}

/// One page of iteration changes with the next cursor.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangePageRecord {
    #[serde(default)]
    pub change_entries: Vec<ChangeEntryRecord>,
    #[serde(default)]
    pub next_skip: Option<u32>,
    #[serde(default)]
    pub next_top: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewerRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub unique_name: Option<String>,
    #[serde(default)]
    pub vote: i64,
    #[serde(default)]
    pub is_required: Option<bool>,
    #[serde(default)]
    pub is_container: Option<bool>,
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default)]
    pub has_declined: Option<bool>,
    #[serde(default)]
    pub voted_for: Option<Vec<IdentityRef>>,
    #[serde(default)]
    pub container: Option<IdentityRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkItemRefRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StatusContextRecord {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StatusRecord {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub context: Option<StatusContextRecord>,
    #[serde(default)]
    pub iteration_id: Option<i64>,
    #[serde(default)]
    pub created_date: Option<String>,
    #[serde(default)]
    pub updated_date: Option<String>,
    #[serde(default)]
    pub target_url: Option<String>,
    #[serde(default)]
    pub is_blocking: Option<bool>,
    #[serde(default)]
    pub is_required: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PolicyTypeRef {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PolicyConfigurationRecord {
    #[serde(default)]
    pub id: Option<serde_json::Value>,
    #[serde(default)]
    pub is_enabled: Option<bool>,
    #[serde(default)]
    pub is_blocking: Option<bool>,
    #[serde(default, rename = "type")]
    pub policy_type: Option<PolicyTypeRef>,
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PolicyEvalRecord {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub policy_type_name: Option<String>,
    #[serde(default)]
    pub policy_type_id: Option<String>,
    #[serde(default)]
    pub configuration_id: Option<String>,
    #[serde(default)]
    pub is_blocking: Option<bool>,
    #[serde(default)]
    pub is_enabled: Option<bool>,
    #[serde(default)]
    pub configuration: Option<PolicyConfigurationRecord>,
    #[serde(default)]
    pub context: Option<serde_json::Value>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub evaluation_id: Option<String>,
    #[serde(default)]
    pub details_url: Option<String>,
    #[serde(default, rename = "_links")]
    pub links: Option<serde_json::Value>,
    #[serde(default)]
    pub started_date: Option<String>,
    #[serde(default)]
    pub completed_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelationRecord {
    #[serde(default)]
    pub rel: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub attributes: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelationSnapshot {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub rev: i64,
    #[serde(default)]
    pub fields: Option<serde_json::Value>,
    #[serde(default)]
    pub relations: Vec<RelationRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelationEdit {
    Add {
        url: String,
        comment: Option<String>,
    },
    Remove {
        index: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IdentityRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub unique_name: Option<String>,
}
