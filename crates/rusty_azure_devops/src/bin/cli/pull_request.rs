//! Pull request command glue for `ado-cli`: envelope printing and
//! human-readable rendering for the pull request operations.

use rusty_azure_devops::CommandError;
use rusty_azure_devops::domain::pull_request::{
    Branch, Page, PrError, PullRequestToolResult, Repository,
};
use rusty_azure_devops::escape_terminal_inline;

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
