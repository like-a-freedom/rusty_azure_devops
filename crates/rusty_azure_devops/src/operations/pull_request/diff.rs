//! Bounded unified diff rendering for pull request changes.

use azure_devops_client::pull_request as port;
use tokio::sync::Semaphore;

use super::changes::{
    change_from_port, ensure_iterations_supported, find_raw_change_with_deadline,
};
use super::{PrScope, PullRequestOperations, resolve_project, resolve_repository};
use crate::domain::pull_request::{
    FileDiff, GetPullRequestDiffParams, PrError, PrReason, observed_commit_id,
    validated_compare_to, validated_iteration, validated_pull_request_id, validated_selector,
    validated_tracking_id,
};

/// Maximum item size accepted per side (512 KiB).
pub(crate) const MAX_SIDE_BYTES: usize = 512 * 1024;
/// Maximum generated unified diff size (1 MiB).
pub(crate) const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
/// Maximum LCS dynamic programming cell count after stripping common prefix/suffix.
pub(crate) const MAX_LCS_CELLS: usize = 2_000_000;
const CONTEXT_LINES: usize = 3;
const DIFF_WORKERS: usize = 4;

static DIFF_SEMAPHORE: Semaphore = Semaphore::const_new(DIFF_WORKERS);

/// Output of rendering one file diff locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiffContent {
    pub unified_diff: Option<String>,
    pub omission_reason: Option<String>,
}

impl FileDiffContent {
    fn diff(patch: String) -> Self {
        Self {
            unified_diff: Some(patch),
            omission_reason: None,
        }
    }

    fn omitted(reason: &'static str) -> Self {
        Self {
            unified_diff: None,
            omission_reason: Some(reason.to_string()),
        }
    }
}

impl PullRequestOperations {
    /// Fetch exact commit contents for one tracked change and render a bounded
    /// unified diff locally.
    pub async fn get_pull_request_diff(
        &self,
        params: GetPullRequestDiffParams,
    ) -> Result<FileDiff, PrError> {
        self.with_operation("get_pull_request_diff", |deadline| async move {
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;
            let iteration = validated_iteration(params.iteration)?;
            let compare_to = validated_compare_to(params.compare_to.unwrap_or(0), iteration)?;
            let change_tracking_id = validated_tracking_id(params.change_tracking_id)?;

            let client = self.client()?;
            let project = resolve_project(client, &project_selector, deadline.clone()).await?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await?;
            let scope = PrScope {
                project_id: resolved.project.id,
                repository_id: resolved.repository.id,
                pull_request_id,
            };

            let iterations = match client
                .list_pull_request_iterations(
                    &scope.project_id,
                    &scope.repository_id,
                    scope.pull_request_id,
                    deadline.clone(),
                )
                .await
            {
                Ok(raw) if raw.is_empty() => {
                    ensure_iterations_supported(
                        client,
                        &scope.project_id,
                        &scope.repository_id,
                        scope.pull_request_id,
                        deadline.clone(),
                    )
                    .await?;
                    raw
                }
                Ok(raw) => raw,
                Err(error) if error.kind() == port::PrClientErrorKind::NotFound => {
                    ensure_iterations_supported(
                        client,
                        &scope.project_id,
                        &scope.repository_id,
                        scope.pull_request_id,
                        deadline.clone(),
                    )
                    .await?;
                    return Err(PrError::from(error));
                }
                Err(error) => return Err(PrError::from(error)),
            };

            let (old_commit_id, new_commit_id) =
                resolve_commit_pair(&iterations, pull_request_id, iteration, compare_to)?;

            let raw_change = find_raw_change_with_deadline(
                client,
                &scope,
                iteration,
                compare_to,
                change_tracking_id,
                deadline.clone(),
            )
            .await?;
            let git_object_type = raw_change.git_object_type.clone();
            let change = change_from_port(raw_change)?;

            if change.is_folder || git_object_type.as_deref() == Some("tree") {
                return Err(PrError::invalid_input(
                    "change_tracking_id",
                    "cannot render a diff for a folder",
                ));
            }

            let is_add = has_change_flag(change.change_type.as_deref(), "add");
            let is_delete = has_change_flag(change.change_type.as_deref(), "delete");

            let old_path = if is_add {
                None
            } else {
                change.old_path.clone().or_else(|| change.new_path.clone())
            };
            let new_path = if is_delete {
                None
            } else {
                change.new_path.clone()
            };

            let base_diff = |content: FileDiffContent| FileDiff {
                change_tracking_id: change.change_tracking_id,
                change_type: change.change_type.clone(),
                old_path: old_path.clone(),
                new_path: new_path.clone(),
                old_commit_id: old_commit_id.clone(),
                new_commit_id: new_commit_id.clone(),
                iteration,
                compare_to,
                unified_diff: content.unified_diff,
                omission_reason: content.omission_reason,
            };

            if git_object_type.as_deref() == Some("commit") {
                return Ok(base_diff(FileDiffContent::omitted("submodule")));
            }

            if !is_add && old_path.is_none() {
                return Err(PrError::new(
                    PrReason::UpstreamRejected,
                    "change entry is missing its old path",
                ));
            }
            if !is_delete && new_path.is_none() {
                return Err(PrError::new(
                    PrReason::UpstreamRejected,
                    "change entry is missing its new path",
                ));
            }

            let old_future = async {
                match old_path.as_deref() {
                    Some(path) => {
                        client
                            .get_item_content(
                                &scope.project_id,
                                &scope.repository_id,
                                path,
                                &old_commit_id,
                                MAX_SIDE_BYTES,
                                deadline.clone(),
                            )
                            .await
                    }
                    None => Ok(Vec::new()),
                }
            };
            let new_future = async {
                match new_path.as_deref() {
                    Some(path) => {
                        client
                            .get_item_content(
                                &scope.project_id,
                                &scope.repository_id,
                                path,
                                &new_commit_id,
                                MAX_SIDE_BYTES,
                                deadline.clone(),
                            )
                            .await
                    }
                    None => Ok(Vec::new()),
                }
            };

            let (old_res, new_res) = tokio::join!(old_future, new_future);
            let old_bytes = match old_res {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == port::PrClientErrorKind::ResponseTooLarge => {
                    return Ok(base_diff(FileDiffContent::omitted("size_limit")));
                }
                Err(error) => return Err(PrError::from(error)),
            };
            let new_bytes = match new_res {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == port::PrClientErrorKind::ResponseTooLarge => {
                    return Ok(base_diff(FileDiffContent::omitted("size_limit")));
                }
                Err(error) => return Err(PrError::from(error)),
            };

            let old_label = old_path
                .as_deref()
                .map(|path| format!("a/{}", path.trim_start_matches('/')))
                .unwrap_or_else(|| "/dev/null".to_string());
            let new_label = new_path
                .as_deref()
                .map(|path| format!("b/{}", path.trim_start_matches('/')))
                .unwrap_or_else(|| "/dev/null".to_string());
            let rename_labels = match (old_path.as_deref(), new_path.as_deref()) {
                (Some(old_p), Some(new_p)) if old_p != new_p => Some((
                    old_p.trim_start_matches('/').to_string(),
                    new_p.trim_start_matches('/').to_string(),
                )),
                _ => None,
            };

            let content = render_diff_bounded(
                old_bytes,
                new_bytes,
                old_label,
                new_label,
                rename_labels,
                &deadline,
            )
            .await?;
            Ok(base_diff(content))
        })
        .await
    }
}

/// Render a deterministic UTF-8 unified diff with three context lines,
/// bounded by 512 KiB per side, 1 MiB output and 2,000,000 LCS cells.
pub fn render_diff(old: &[u8], new: &[u8]) -> FileDiffContent {
    render_diff_with_headers(old, new, "a", "b", None)
}

async fn render_diff_bounded(
    old: Vec<u8>,
    new: Vec<u8>,
    old_label: String,
    new_label: String,
    rename_labels: Option<(String, String)>,
    deadline: &port::PrRequestDeadline,
) -> Result<FileDiffContent, PrError> {
    let permit = tokio::time::timeout(deadline.remaining(), DIFF_SEMAPHORE.acquire())
        .await
        .map_err(|_| {
            PrError::new(
                PrReason::UpstreamUnavailable,
                "diff worker queue exceeded the operation budget",
            )
        })?
        .map_err(|_| {
            PrError::new(
                PrReason::UpstreamUnavailable,
                "diff worker queue is unavailable",
            )
        })?;

    let rename_ref = rename_labels;
    let join = tokio::task::spawn_blocking(move || {
        let rename = rename_ref
            .as_ref()
            .map(|(old_p, new_p)| (old_p.as_str(), new_p.as_str()));
        render_diff_with_headers(&old, &new, &old_label, &new_label, rename)
    });
    let result = tokio::time::timeout(deadline.remaining(), join)
        .await
        .map_err(|_| {
            PrError::new(
                PrReason::UpstreamUnavailable,
                "diff rendering exceeded the operation budget",
            )
        })?
        .map_err(|_| PrError::new(PrReason::UpstreamUnavailable, "diff worker failed"))?;
    drop(permit);
    Ok(result)
}

fn render_diff_with_headers(
    old: &[u8],
    new: &[u8],
    old_label: &str,
    new_label: &str,
    rename_labels: Option<(&str, &str)>,
) -> FileDiffContent {
    if old.len() > MAX_SIDE_BYTES || new.len() > MAX_SIDE_BYTES {
        return FileDiffContent::omitted("size_limit");
    }
    if old.contains(&0) || new.contains(&0) {
        return FileDiffContent::omitted("binary");
    }
    let (Ok(old_str), Ok(new_str)) = (std::str::from_utf8(old), std::str::from_utf8(new)) else {
        return FileDiffContent::omitted("non_utf8");
    };
    if is_lfs_pointer(old_str) || is_lfs_pointer(new_str) {
        return FileDiffContent::omitted("lfs");
    }

    let old_lines = split_diff_lines(old_str);
    let new_lines = split_diff_lines(new_str);

    let prefix = old_lines
        .iter()
        .zip(new_lines.iter())
        .take_while(|(a, b)| a == b)
        .count();

    let old_rem = old_lines.len() - prefix;
    let new_rem = new_lines.len() - prefix;
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take(old_rem.min(new_rem))
        .take_while(|(a, b)| a == b)
        .count();

    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];

    if old_mid.is_empty() && new_mid.is_empty() {
        if let Some((old_p, new_p)) = rename_labels {
            let patch = format!("rename from {old_p}\nrename to {new_p}\n");
            if patch.len() > MAX_OUTPUT_BYTES {
                return FileDiffContent::omitted("size_limit");
            }
            return FileDiffContent::diff(patch);
        }
        return FileDiffContent::diff(String::new());
    }

    let Some(mid_ops) = compute_mid_ops(old_mid, new_mid) else {
        return FileDiffContent::omitted("work_limit");
    };

    let mut ops = Vec::with_capacity(prefix + mid_ops.len() + suffix);
    ops.extend(old_lines[..prefix].iter().copied().map(DiffOp::Keep));
    ops.extend(mid_ops);
    ops.extend(
        old_lines[old_lines.len() - suffix..]
            .iter()
            .copied()
            .map(DiffOp::Keep),
    );

    format_unified_diff(&ops, old_label, new_label)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DiffLine<'a> {
    text: &'a str,
    has_nl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffOp<'a> {
    Keep(DiffLine<'a>),
    Delete(DiffLine<'a>),
    Insert(DiffLine<'a>),
}

fn split_diff_lines(text: &str) -> Vec<DiffLine<'_>> {
    if text.is_empty() {
        return Vec::new();
    }
    let has_trailing_nl = text.ends_with('\n');
    let body = if has_trailing_nl {
        &text[..text.len() - 1]
    } else {
        text
    };
    let parts: Vec<&str> = body.split('\n').collect();
    let last_idx = parts.len().saturating_sub(1);
    parts
        .into_iter()
        .enumerate()
        .map(|(idx, line)| DiffLine {
            text: line,
            has_nl: idx < last_idx || has_trailing_nl,
        })
        .collect()
}

fn compute_mid_ops<'a>(
    old_mid: &[DiffLine<'a>],
    new_mid: &[DiffLine<'a>],
) -> Option<Vec<DiffOp<'a>>> {
    let m = old_mid.len();
    let n = new_mid.len();
    if m == 0 {
        return Some(new_mid.iter().copied().map(DiffOp::Insert).collect());
    }
    if n == 0 {
        return Some(old_mid.iter().copied().map(DiffOp::Delete).collect());
    }

    let rows = m.checked_add(1)?;
    let cols = n.checked_add(1)?;
    let cells = rows.checked_mul(cols)?;
    if cells > MAX_LCS_CELLS {
        return None;
    }

    let mut dp = vec![0u32; cells];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * cols + j] = if old_mid[i] == new_mid[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut ops = Vec::with_capacity(m + n);
    let mut i = 0;
    let mut j = 0;
    while i < m && j < n {
        if old_mid[i] == new_mid[j] {
            ops.push(DiffOp::Keep(old_mid[i]));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            ops.push(DiffOp::Delete(old_mid[i]));
            i += 1;
        } else {
            ops.push(DiffOp::Insert(new_mid[j]));
            j += 1;
        }
    }
    while i < m {
        ops.push(DiffOp::Delete(old_mid[i]));
        i += 1;
    }
    while j < n {
        ops.push(DiffOp::Insert(new_mid[j]));
        j += 1;
    }
    Some(ops)
}

fn format_unified_diff(ops: &[DiffOp<'_>], old_label: &str, new_label: &str) -> FileDiffContent {
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for (idx, op) in ops.iter().enumerate() {
        if matches!(op, DiffOp::Keep(_)) {
            continue;
        }
        let start = idx.saturating_sub(CONTEXT_LINES);
        let end = (idx + 1 + CONTEXT_LINES).min(ops.len());
        match hunks.last_mut() {
            Some((_, prev_end)) if start <= *prev_end => {
                *prev_end = end;
            }
            _ => hunks.push((start, end)),
        }
    }

    if hunks.is_empty() {
        return FileDiffContent::diff(String::new());
    }

    let mut old_before = Vec::with_capacity(ops.len() + 1);
    let mut new_before = Vec::with_capacity(ops.len() + 1);
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    for op in ops {
        old_before.push(old_pos);
        new_before.push(new_pos);
        match op {
            DiffOp::Keep(_) => {
                old_pos += 1;
                new_pos += 1;
            }
            DiffOp::Delete(_) => old_pos += 1,
            DiffOp::Insert(_) => new_pos += 1,
        }
    }
    old_before.push(old_pos);
    new_before.push(new_pos);

    let mut out = String::new();
    if push_checked(&mut out, &format!("--- {old_label}\n+++ {new_label}\n")).is_err() {
        return FileDiffContent::omitted("size_limit");
    }

    for (start, end) in hunks {
        let old_count = ops[start..end]
            .iter()
            .filter(|op| matches!(op, DiffOp::Keep(_) | DiffOp::Delete(_)))
            .count();
        let new_count = ops[start..end]
            .iter()
            .filter(|op| matches!(op, DiffOp::Keep(_) | DiffOp::Insert(_)))
            .count();
        let old_start = if old_count == 0 {
            old_before[start]
        } else {
            old_before[start] + 1
        };
        let new_start = if new_count == 0 {
            new_before[start]
        } else {
            new_before[start] + 1
        };

        let header = format!(
            "@@ -{} +{} @@\n",
            format_range(old_start, old_count),
            format_range(new_start, new_count)
        );
        if push_checked(&mut out, &header).is_err() {
            return FileDiffContent::omitted("size_limit");
        }

        for op in &ops[start..end] {
            let (prefix, line) = match op {
                DiffOp::Keep(line) => (' ', line),
                DiffOp::Delete(line) => ('-', line),
                DiffOp::Insert(line) => ('+', line),
            };
            if push_char_checked(&mut out, prefix).is_err()
                || push_checked(&mut out, line.text).is_err()
                || push_char_checked(&mut out, '\n').is_err()
            {
                return FileDiffContent::omitted("size_limit");
            }
            if !line.has_nl && push_checked(&mut out, "\\ No newline at end of file\n").is_err() {
                return FileDiffContent::omitted("size_limit");
            }
        }
    }

    FileDiffContent::diff(out)
}

fn push_checked(out: &mut String, piece: &str) -> Result<(), ()> {
    if out.len().saturating_add(piece.len()) > MAX_OUTPUT_BYTES {
        return Err(());
    }
    out.push_str(piece);
    Ok(())
}

fn push_char_checked(out: &mut String, ch: char) -> Result<(), ()> {
    if out.len().saturating_add(ch.len_utf8()) > MAX_OUTPUT_BYTES {
        return Err(());
    }
    out.push(ch);
    Ok(())
}

fn format_range(start: usize, count: usize) -> String {
    if count == 1 {
        start.to_string()
    } else {
        format!("{start},{count}")
    }
}

fn is_lfs_pointer(text: &str) -> bool {
    let mut lines = text.lines();
    let Some(first) = lines.next() else {
        return false;
    };
    first == "version https://git-lfs.github.com/spec/v1"
        && lines.any(|line| line.starts_with("oid sha256:"))
}

fn has_change_flag(change_type: Option<&str>, flag: &str) -> bool {
    change_type.is_some_and(|value| value.split(',').any(|part| part.trim() == flag))
}

fn resolve_commit_pair(
    iterations: &[port::PullRequestIteration],
    pull_request_id: i64,
    iteration: u32,
    compare_to: u32,
) -> Result<(String, String), PrError> {
    let target_iter = iterations
        .iter()
        .find(|entry| entry.id == iteration as i64)
        .ok_or_else(|| {
            PrError::new(
                PrReason::NotFound,
                format!("iteration {iteration} was not found on pull request {pull_request_id}"),
            )
        })?;
    let new_raw = target_iter.source_commit_id.as_deref().ok_or_else(|| {
        PrError::new(
            PrReason::UpstreamRejected,
            format!("iteration {iteration} does not carry a source commit ID"),
        )
    })?;
    let new_commit_id = observed_commit_id(new_raw, "new commit ID")?;

    let old_raw = if compare_to == 0 {
        target_iter
            .common_commit_id
            .as_deref()
            .or(target_iter.target_commit_id.as_deref())
            .ok_or_else(|| {
                PrError::new(
                    PrReason::UpstreamRejected,
                    format!("iteration {iteration} does not carry a base commit ID"),
                )
            })?
    } else {
        let base_iter = iterations
            .iter()
            .find(|entry| entry.id == compare_to as i64)
            .ok_or_else(|| {
                PrError::new(
                    PrReason::NotFound,
                    format!(
                        "iteration {compare_to} was not found on pull request {pull_request_id}"
                    ),
                )
            })?;
        base_iter.source_commit_id.as_deref().ok_or_else(|| {
            PrError::new(
                PrReason::UpstreamRejected,
                format!("iteration {compare_to} does not carry a source commit ID"),
            )
        })?
    };
    let old_commit_id = observed_commit_id(old_raw, "old commit ID")?;
    Ok((old_commit_id, new_commit_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_hunks_and_three_context_lines() {
        let old = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n";
        let new = b"1\n2\n3\n4\nFIVE\n6\n7\n8\n9\n10\n11\n12\nTHIRTEEN\n14\n";
        let diff = render_diff(old, new);
        assert_eq!(diff.omission_reason, None);
        assert_eq!(
            diff.unified_diff.as_deref(),
            Some(
                "--- a\n+++ b\n@@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+FIVE\n 6\n 7\n 8\n@@ -10,5 +10,5 @@\n 10\n 11\n 12\n-13\n+THIRTEEN\n 14\n"
            )
        );
    }

    #[test]
    fn add_delete_and_no_newline_markers() {
        let added = render_diff(b"", b"hello");
        assert_eq!(
            added.unified_diff.as_deref(),
            Some("--- a\n+++ b\n@@ -0,0 +1 @@\n+hello\n\\ No newline at end of file\n")
        );

        let deleted = render_diff(b"bye\n", b"");
        assert_eq!(
            deleted.unified_diff.as_deref(),
            Some("--- a\n+++ b\n@@ -1 +0,0 @@\n-bye\n")
        );

        let nl_added = render_diff(b"a\nb", b"a\nb\n");
        assert_eq!(
            nl_added.unified_diff.as_deref(),
            Some("--- a\n+++ b\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+b\n")
        );
    }

    #[test]
    fn omission_reasons_binary_non_utf8_lfs_sizes_and_work_cap() {
        assert_eq!(
            render_diff(b"ok\n", b"\x00\x01\x02")
                .omission_reason
                .as_deref(),
            Some("binary")
        );
        assert_eq!(
            render_diff(b"ok\n", b"\xff\xfe").omission_reason.as_deref(),
            Some("non_utf8")
        );
        let lfs = b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n";
        assert_eq!(
            render_diff(b"", lfs).omission_reason.as_deref(),
            Some("lfs")
        );

        let side_over = vec![b'x'; MAX_SIDE_BYTES + 1];
        assert_eq!(
            render_diff(&side_over, b"x\n").omission_reason.as_deref(),
            Some("size_limit")
        );

        let side_exact = vec![b'x'; MAX_SIDE_BYTES];
        assert_eq!(render_diff(&side_exact, &side_exact).omission_reason, None);

        // Build ~512 KiB per side with completely distinct lines so output > 1 MiB.
        let mut old_big = String::new();
        let mut new_big = String::new();
        for i in 0..500 {
            old_big.push_str(&format!("{i:04}{}\n", "a".repeat(1043)));
            new_big.push_str(&format!("{i:04}{}\n", "b".repeat(1043)));
        }
        assert!(old_big.len() <= MAX_SIDE_BYTES && new_big.len() <= MAX_SIDE_BYTES);
        let out_over = render_diff(old_big.as_bytes(), new_big.as_bytes());
        assert_eq!(out_over.omission_reason.as_deref(), Some("size_limit"));
        assert!(out_over.unified_diff.is_none());

        // > 2,000,000 LCS cells (1500 x 1500 = 2,253,001).
        let mut old_many = String::new();
        let mut new_many = String::new();
        for i in 0..1500 {
            old_many.push_str(&format!("old_{i}\n"));
            new_many.push_str(&format!("new_{i}\n"));
        }
        let work_over = render_diff(old_many.as_bytes(), new_many.as_bytes());
        assert_eq!(work_over.omission_reason.as_deref(), Some("work_limit"));
        assert!(work_over.unified_diff.is_none());
    }
}
