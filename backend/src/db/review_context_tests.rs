use super::*;

#[test]
fn adopt_live_pr_head_moves_an_open_pr_only_while_its_run_is_active() {
    let db = Db::for_test().open().unwrap();
    db.ensure_temp_repo_for_index(1, "acme/repo").unwrap();
    db.conn.execute("INSERT INTO pull_requests (repo_id,number,title,author,head_sha,base_ref,base_sha,review_lane,last_synced_at,created_at,updated_at) VALUES (1,1,'PR','author','old','main','base','reviewing',1,1,1)", []).unwrap();
    let pr_id = db.conn.last_insert_rowid();
    let run = |status: &str| {
        db.conn
            .execute(
                "INSERT INTO review_runs (pr_id,head_sha,status,created_at,updated_at) VALUES ($1,'old',$2,1,1)",
                params![pr_id, status],
            )
            .unwrap();
        db.conn.last_insert_rowid()
    };
    let status = |run_id: i64| db.review_run_by_id(run_id).unwrap().unwrap().status;
    let cancelled = run("cancelled");
    assert_eq!(
        db.adopt_live_pr_head(cancelled, pr_id, "old", "new", "restart")
            .unwrap(),
        None
    );
    assert_eq!(status(cancelled), "cancelled");
    let stale = run("running");
    assert_eq!(
        db.adopt_live_pr_head(stale, pr_id, "other", "new", "restart").unwrap(),
        Some(false)
    );
    assert_eq!(status(stale), "running");
    assert_eq!(db.pr_review_start_state(pr_id).unwrap().0, "old");
    assert_eq!(
        db.adopt_live_pr_head(stale, pr_id, "old", "new", "restart").unwrap(),
        Some(true)
    );
    assert_eq!(status(stale), "superseded");
    assert_eq!(db.pr_review_start_state(pr_id).unwrap().0, "new");
    db.conn
        .execute(
            "UPDATE pull_requests SET state = 'closed' WHERE id = $1",
            params![pr_id],
        )
        .unwrap();
    let closed = run("running");
    assert_eq!(
        db.adopt_live_pr_head(closed, pr_id, "new", "newer", "restart").unwrap(),
        Some(false)
    );
    assert_eq!(status(closed), "running");
}
