//! Pull request command glue for `ado-cli`: envelope printing and
//! human-readable rendering for the pull request operations.

use rusty_azure_devops::CommandError;
use rusty_azure_devops::domain::pull_request::{
    AutoCompleteState, Branch, Change, Checks, CommentAck, Commit, CompletionReceipt, FileDiff,
    Iteration, Page, PrError, PullRequest, PullRequestIdentity, PullRequestSummary,
    PullRequestToolResult, RelationState, Repository, ReviewComment, Reviewer, ReviewerAck, Thread,
    VoteReceipt, WorkItemRef, Write,
};
use rusty_azure_devops::{escape_terminal, escape_terminal_inline};

/// Print one pull request result as the shared success envelope.
fn print_envelope<T: serde::Serialize>(data: T) {
    let envelope = PullRequestToolResult::success(data);
    println!(
        "{}",
        serde_json::to_string_pretty(&envelope).unwrap_or_else(|_| "{}".to_string())
    );
}

/// Report a result: JSON goes out as the envelope, text as a short digest.
pub(crate) fn report<T: serde::Serialize>(
    result: Result<T, PrError>,
    json: bool,
    human: impl FnOnce(&T),
) {
    match result {
        Ok(data) => {
            if json {
                print_envelope(data);
            } else {
                human(&data);
            }
        }
        Err(error) => CommandError::from(error).report(json),
    }
}

/// Report a mutation: JSON goes out as the written envelope, text as a digest
/// beside the write outcome.
pub(crate) fn report_write<T: serde::Serialize>(
    result: Result<Write<T>, PrError>,
    json: bool,
    human: impl FnOnce(&Write<T>),
) {
    match result {
        Ok(written) => {
            if json {
                let envelope = PullRequestToolResult::success_written(written);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&envelope).unwrap_or_else(|_| "{}".to_string())
                );
            } else {
                human(&written);
            }
        }
        Err(error) => CommandError::from(error).report(json),
    }
}

fn print_page<T>(page: &Page<T>) {
    if let Some(cursor) = &page.next_cursor {
        println!("Next cursor: {}", escape_terminal_inline(cursor));
    } else {
        println!("No more pages.");
    }
}

pub(crate) fn repositories(page: &Page<Repository>) {
    if page.items.is_empty() {
        println!("No repositories on this page.");
    }
    for repository in &page.items {
        println!(
            "{}  {}",
            escape_terminal_inline(&repository.id),
            escape_terminal_inline(&repository.name)
        );
        if let Some(branch) = &repository.default_branch {
            println!("  default branch: {}", escape_terminal_inline(branch));
        }
        if let Some(url) = &repository.web_url {
            println!("  web: {}", escape_terminal_inline(url));
        }
    }
    print_page(page);
}

pub(crate) fn branches(page: &Page<Branch>) {
    if page.items.is_empty() {
        println!("No branches on this page.");
    }
    for branch in &page.items {
        println!(
            "{}  {}",
            escape_terminal_inline(&branch.object_id),
            escape_terminal_inline(&branch.ref_name)
        );
    }
    print_page(page);
}

fn who(identity: &PullRequestIdentity) -> String {
    escape_terminal_inline(
        identity
            .display_name
            .as_deref()
            .or(identity.unique_name.as_deref())
            .unwrap_or(&identity.id),
    )
}

pub(crate) fn pull_request_summaries(page: &Page<PullRequestSummary>) {
    if page.items.is_empty() {
        println!("No pull requests on this page.");
    }
    for item in &page.items {
        let draft = if item.is_draft == Some(true) {
            " [draft]"
        } else {
            ""
        };
        println!(
            "#{}  {}{}  {}",
            item.pull_request_id,
            escape_terminal_inline(item.status.as_deref().unwrap_or("unknown")),
            draft,
            escape_terminal_inline(item.title.as_deref().unwrap_or("(no title)"))
        );
        println!(
            "  {} -> {}",
            escape_terminal_inline(item.source_ref_name.as_deref().unwrap_or("?")),
            escape_terminal_inline(item.target_ref_name.as_deref().unwrap_or("?"))
        );
        if let Some(author) = &item.created_by {
            println!("  by {}", who(author));
        }
        if let Some(url) = &item.web_url {
            println!("  web: {}", escape_terminal_inline(url));
        }
    }
    print_page(page);
}

pub(crate) fn pull_request_detail(pull_request: &PullRequest) {
    let draft = if pull_request.is_draft == Some(true) {
        " [draft]"
    } else {
        ""
    };
    println!(
        "#{}  {}{}  {}",
        pull_request.pull_request_id,
        escape_terminal_inline(pull_request.status.as_deref().unwrap_or("unknown")),
        draft,
        escape_terminal_inline(pull_request.title.as_deref().unwrap_or("(no title)"))
    );
    println!(
        "  {} -> {}",
        escape_terminal_inline(pull_request.source_ref_name.as_deref().unwrap_or("?")),
        escape_terminal_inline(pull_request.target_ref_name.as_deref().unwrap_or("?"))
    );
    if let Some(commit) = &pull_request.source_commit_id {
        println!("  source commit: {}", escape_terminal_inline(commit));
    }
    if let Some(commit) = &pull_request.target_commit_id {
        println!("  target commit: {}", escape_terminal_inline(commit));
    }
    if let Some(status) = &pull_request.merge_status {
        println!("  merge status: {}", escape_terminal_inline(status));
    }
    if let Some(author) = &pull_request.created_by {
        println!("  author: {}", who(author));
    }
    for reviewer in &pull_request.reviewers {
        let required = if reviewer.is_required == Some(true) {
            " (required)"
        } else {
            ""
        };
        println!(
            "  reviewer: {} vote {}{}",
            who(&reviewer.identity),
            reviewer.vote,
            required
        );
    }
    if let Some(url) = &pull_request.web_url {
        println!("  web: {}", escape_terminal_inline(url));
    }
    if let Some(description) = &pull_request.description {
        println!();
        println!("{}", escape_terminal_inline(description));
    }
}

pub(crate) fn created(written: &Write<PullRequest>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    pull_request_detail(&written.data);
}

pub(crate) fn updated(written: &Write<PullRequest>) {
    created(written);
}

pub(crate) fn threads(page: &Page<Thread>) {
    if page.items.is_empty() {
        println!("No review threads on this page.");
    }
    for thread in &page.items {
        thread_detail(thread);
    }
    print_page(page);
}

pub(crate) fn thread(thread: &Thread) {
    thread_detail(thread);
}

pub(crate) fn thread_created(written: &Write<Thread>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    thread_detail(&written.data);
}

pub(crate) fn comment_created(written: &Write<ReviewComment>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    comment_detail(&written.data);
}

pub(crate) fn comment_updated(written: &Write<ReviewComment>) {
    comment_created(written);
}

pub(crate) fn comment_deleted(written: &Write<CommentAck>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    let tombstone = match written.data.tombstone_retained {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    println!(
        "Deleted comment #{} in thread #{} (tombstone retained: {tombstone})",
        written.data.comment_id, written.data.thread_id
    );
}

fn comment_detail(comment: &ReviewComment) {
    let author = comment
        .author
        .as_ref()
        .map(|identity| {
            identity
                .display_name
                .as_deref()
                .or(identity.unique_name.as_deref())
                .unwrap_or(identity.id.as_str())
        })
        .unwrap_or("unknown");
    let kind = match comment.comment_type.as_deref() {
        Some("system") => " [system]",
        Some("codeChange") => " [code change]",
        _ => "",
    };
    let deleted = if comment.is_deleted == Some(true) {
        " [deleted]"
    } else {
        ""
    };
    println!(
        "#{} {}{}{}",
        comment.id,
        escape_terminal_inline(author),
        kind,
        deleted
    );
    if let Some(content) = &comment.content {
        println!("  {}", escape_terminal_inline(content));
    }
}

pub(crate) fn commits(page: &Page<Commit>) {
    if page.items.is_empty() {
        println!("No commits on this page.");
    }
    for commit in &page.items {
        let author = commit
            .author
            .as_ref()
            .and_then(|author| author.name.as_deref())
            .unwrap_or("unknown");
        let short = commit.commit_id.get(..8).unwrap_or(&commit.commit_id);
        println!(
            "{}  {}  {}",
            escape_terminal_inline(short),
            escape_terminal_inline(author),
            escape_terminal_inline(commit.subject.as_deref().unwrap_or("(no subject)"))
        );
        if let Some(date) = commit
            .author
            .as_ref()
            .and_then(|author| author.date.as_deref())
        {
            println!("  date: {}", escape_terminal_inline(date));
        }
    }
    print_page(page);
}

pub(crate) fn iterations(page: &Page<Iteration>) {
    if page.items.is_empty() {
        println!("No iterations on this page.");
    }
    for iteration in &page.items {
        println!(
            "#{}  {} -> {}  common: {}",
            iteration.id,
            escape_terminal_inline(iteration.source_commit_id.as_deref().unwrap_or("?")),
            escape_terminal_inline(iteration.target_commit_id.as_deref().unwrap_or("?")),
            escape_terminal_inline(iteration.common_commit_id.as_deref().unwrap_or("?"))
        );
        if let Some(reason) = &iteration.reason {
            println!("  reason: {}", escape_terminal_inline(reason));
        }
    }
    print_page(page);
}

pub(crate) fn changes(page: &Page<Change>) {
    if page.items.is_empty() {
        println!("No changes on this page.");
    }
    for change in &page.items {
        println!(
            "#{}  {}  {} -> {}",
            change.change_tracking_id,
            escape_terminal_inline(change.change_type.as_deref().unwrap_or("unknown")),
            escape_terminal_inline(change.old_path.as_deref().unwrap_or("?")),
            escape_terminal_inline(change.new_path.as_deref().unwrap_or("?"))
        );
    }
    print_page(page);
}

pub(crate) fn file_diff(diff: &FileDiff) {
    println!(
        "#{}  {}  {} -> {}",
        diff.change_tracking_id,
        escape_terminal_inline(diff.change_type.as_deref().unwrap_or("unknown")),
        escape_terminal_inline(diff.old_path.as_deref().unwrap_or("/dev/null")),
        escape_terminal_inline(diff.new_path.as_deref().unwrap_or("/dev/null"))
    );
    println!(
        "  commits: {} -> {} (iteration {} vs {})",
        escape_terminal_inline(&diff.old_commit_id),
        escape_terminal_inline(&diff.new_commit_id),
        diff.iteration,
        diff.compare_to
    );
    if let Some(reason) = &diff.omission_reason {
        println!("  omitted: {}", escape_terminal_inline(reason));
    }
    if let Some(patch) = &diff.unified_diff {
        if patch.is_empty() {
            println!("  (no content difference)");
        } else {
            print!("{}", escape_terminal(patch));
            if !patch.ends_with('\n') {
                println!();
            }
        }
    }
}

pub(crate) fn reviewers(page: &Page<Reviewer>) {
    if page.items.is_empty() {
        println!("No reviewers assigned.");
    }
    for entry in &page.items {
        reviewer_line(entry);
    }
    print_page(page);
}

pub(crate) fn reviewer_written(written: &Write<Reviewer>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    reviewer_line(&written.data);
}

pub(crate) fn reviewer_removed(written: &Write<ReviewerAck>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    println!(
        "Removed reviewer {} from pull request #{}.",
        escape_terminal_inline(&written.data.reviewer_id),
        written.data.pull_request_id
    );
}

pub(crate) fn vote_receipt(written: &Write<VoteReceipt>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    println!(
        "Pull request #{} vote recorded:",
        written.data.pull_request_id
    );
    reviewer_line(&written.data.reviewer);
    println!(
        "  source commit: {} (expected {})",
        escape_terminal_inline(&written.data.observed_source_commit),
        escape_terminal_inline(&written.data.expected_source_commit)
    );
    if written.data.head_changed_after_vote {
        println!("  warning: source branch head changed after vote was cast");
    }
}

pub(crate) fn work_items(page: &Page<WorkItemRef>) {
    if page.items.is_empty() {
        println!("No work items associated with this pull request.");
    }
    for item in &page.items {
        println!("#{}  {}", item.id, escape_terminal_inline(&item.url));
    }
    print_page(page);
}

pub(crate) fn relation_state(written: &Write<RelationState>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    println!(
        "WorkItem #{} (rev {}): explicit_relation_present={}",
        written.data.work_item_id, written.data.rev, written.data.explicit_relation_present
    );
    if let Some(git_associated) = written.data.git_associated {
        println!("  git_associated: {git_associated}");
    }
}

pub(crate) fn checks(checks: &Checks) {
    println!(
        "Pull request #{} readiness: {}",
        checks.pull_request_id,
        checks.state.as_str()
    );
    println!(
        "  status: {}  draft: {}  mergeStatus: {}  head_stable: {}",
        escape_terminal_inline(checks.pr_status.as_deref().unwrap_or("unknown")),
        checks
            .is_draft
            .map(|d| d.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        escape_terminal_inline(checks.merge_status.as_deref().unwrap_or("unknown")),
        checks.head_stable
    );
    for blocker in &checks.readiness.blockers {
        println!("  blocker: {}", escape_terminal_inline(blocker));
    }
    for unknown in &checks.readiness.unknowns {
        println!("  unknown: {}", escape_terminal_inline(unknown));
    }
    for pending in &checks.readiness.pending {
        println!("  pending: {}", escape_terminal_inline(pending));
    }
    for err in &checks.source_errors {
        println!(
            "  source error ({}): {} ({})",
            escape_terminal_inline(&err.source),
            err.reason.as_str(),
            escape_terminal_inline(&err.detail)
        );
    }
    println!(
        "  policy evaluations: {}  current/standalone statuses: {}  excluded stale: {}",
        checks.policy_evaluations.len(),
        checks.statuses.len(),
        checks.excluded_stale_statuses
    );
}

fn reviewer_line(reviewer: &Reviewer) {
    let required = match reviewer.is_required {
        Some(true) => "  required",
        Some(false) => "  optional",
        None => "",
    };
    let container = if reviewer.is_container == Some(true) {
        "  [group]"
    } else {
        ""
    };
    println!(
        "{}  vote {}{}{}  {}",
        who(&reviewer.identity),
        reviewer.vote,
        required,
        container,
        escape_terminal_inline(&reviewer.identity.id)
    );
    if !reviewer.voted_for.is_empty() {
        let groups: Vec<String> = reviewer.voted_for.iter().map(who).collect();
        println!("  voted for: {}", groups.join(", "));
    }
}

fn thread_detail(thread: &Thread) {
    let status = thread.status.as_deref().unwrap_or("unknown");
    let deleted = if thread.is_deleted == Some(true) {
        " [deleted]"
    } else {
        ""
    };
    println!(
        "#{}  {}{}  {} comment(s)",
        thread.id,
        escape_terminal_inline(status),
        deleted,
        thread.comments.len()
    );
    if let Some(context) = &thread.thread_context
        && let Some(path) = &context.file_path
    {
        println!("  file: {}", escape_terminal_inline(path));
        if let (Some(start), Some(end)) = (&context.left_file_start, &context.left_file_end) {
            println!(
                "  left: {}:{}..{}:{}",
                start.line, start.offset, end.line, end.offset
            );
        }
        if let (Some(start), Some(end)) = (&context.right_file_start, &context.right_file_end) {
            println!(
                "  right: {}:{}..{}:{}",
                start.line, start.offset, end.line, end.offset
            );
        }
    }
    for comment in &thread.comments {
        let author = comment
            .author
            .as_ref()
            .map(|identity| {
                identity
                    .display_name
                    .as_deref()
                    .or(identity.unique_name.as_deref())
                    .unwrap_or(identity.id.as_str())
            })
            .unwrap_or("unknown");
        let kind = match comment.comment_type.as_deref() {
            Some("system") => " [system]",
            Some("codeChange") => " [code change]",
            _ => "",
        };
        let deleted = if comment.is_deleted == Some(true) {
            " [deleted]"
        } else {
            ""
        };
        println!(
            "  #{} {}{}{}",
            comment.id,
            escape_terminal_inline(author),
            kind,
            deleted
        );
        if let Some(content) = &comment.content {
            println!("    {}", escape_terminal_inline(content));
        }
    }
}

pub(crate) fn auto_complete_state(written: &Write<AutoCompleteState>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    let state = &written.data;
    println!(
        "PR #{} auto-complete: {}",
        state.pull_request_id,
        if state.enabled { "enabled" } else { "disabled" }
    );
    if let Some(by) = &state.auto_complete_set_by {
        println!("  set by: {}", who(by));
    }
    if let Some(strategy) = state
        .completion_options
        .as_ref()
        .and_then(|opts| opts.merge_strategy.as_deref())
    {
        println!("  strategy: {}", escape_terminal_inline(strategy));
    }
    if let Some(note) = &state.future_push_note {
        println!("  note: {}", escape_terminal_inline(note));
    }
}

pub(crate) fn completion_receipt(written: &Write<CompletionReceipt>) {
    println!("Write outcome: {}", written.write_outcome.as_str());
    let receipt = &written.data;
    println!(
        "PR #{} completion: {} (head {})",
        receipt.pull_request_id,
        receipt.state.as_str(),
        escape_terminal_inline(&receipt.expected_source_commit)
    );
    if let Some(status) = &receipt.pr_status {
        println!("  status: {}", escape_terminal_inline(status));
    }
    if let Some(merge_status) = &receipt.merge_status {
        println!("  merge status: {}", escape_terminal_inline(merge_status));
    }
    if let Some(commit_id) = &receipt.merge_commit_id {
        println!("  merge commit: {}", escape_terminal_inline(commit_id));
    }
    if let Some(note) = &receipt.note {
        println!("  note: {}", escape_terminal_inline(note));
    }
}
