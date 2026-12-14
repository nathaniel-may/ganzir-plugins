#![cfg(feature = "serde")]

use ganzir_github::{
    Access, Failure, HttpAnswer, HttpCall, NoRefusal, Operation, Permissions, Read, Repository,
    Request, Response, Step, WriteAnswer,
};
use ganzir_github_pull_requests::*;
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct Custom {
    repo: Repository,
}

impl Operation for Custom {
    const REQUEST_NAME: &'static str = "custom-read";
    const RESPONSE_NAME: &'static str = "custom-read-result";
    const PERMISSION_SETS: &'static [Permissions] = &[Permissions::METADATA];
    type Mode = Read;
    type Output = u64;
    type Refusal = NoRefusal;
    type State = ();

    fn repository(&self) -> &Repository {
        &self.repo
    }

    fn permissions(&self) -> Permissions {
        Permissions::METADATA
    }

    fn start(&self) -> ((), Step<Self>) {
        ((), Step::Complete(42))
    }

    fn advance(&self, _: &mut (), _: &HttpAnswer) -> Step<Self> {
        Step::Complete(42)
    }
}

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    enum Messages {
        CustomRequest(Request<Custom>), CustomResponse(Response<Custom>),
        CommentRequest(Request<Comment>), CommentResponse(Response<Comment>),
        ListRequest(Request<ListFiles>), ListResponse(Response<ListFiles>),
        OpenRequest(Request<OpenPullRequest>), OpenResponse(Response<OpenPullRequest>),
        PullRequest(Request<ReadPullRequest>), PullResponse(Response<ReadPullRequest>),
        ListPullRequestsRequest(Request<ListPullRequests>), ListPullRequestsResponse(Response<ListPullRequests>),
        ListCommitsRequest(Request<ListCommits>), ListCommitsResponse(Response<ListCommits>),
        ListReviewsRequest(Request<ListReviews>), ListReviewsResponse(Response<ListReviews>),
        ListCommentsRequest(Request<ListComments>), ListCommentsResponse(Response<ListComments>),
        ListReviewCommentsRequest(Request<ListReviewComments>), ListReviewCommentsResponse(Response<ListReviewComments>),
        EditPullRequestRequest(Request<EditPullRequest>), EditPullRequestResponse(Response<EditPullRequest>),
        ChangeBaseRequest(Request<ChangeBase>), ChangeBaseResponse(Response<ChangeBase>),
        ClosePullRequestRequest(Request<ClosePullRequest>), ClosePullRequestResponse(Response<ClosePullRequest>),
        ReopenPullRequestRequest(Request<ReopenPullRequest>), ReopenPullRequestResponse(Response<ReopenPullRequest>),
        ConvertToDraftRequest(Request<ConvertToDraft>), ConvertToDraftResponse(Response<ConvertToDraft>),
        ApprovePullRequestRequest(Request<ApprovePullRequest>), ApprovePullRequestResponse(Response<ApprovePullRequest>),
        RequestChangesRequest(Request<RequestChanges>), RequestChangesResponse(Response<RequestChanges>),
        SubmitCommentReviewRequest(Request<SubmitCommentReview>), SubmitCommentReviewResponse(Response<SubmitCommentReview>),
        RequestReviewersRequest(Request<RequestReviewers>), RequestReviewersResponse(Response<RequestReviewers>),
        RemoveReviewerRequestsRequest(Request<RemoveReviewerRequests>), RemoveReviewerRequestsResponse(Response<RemoveReviewerRequests>),
        AddLabelsRequest(Request<AddLabels>), AddLabelsResponse(Response<AddLabels>),
        RemoveLabelRequest(Request<RemoveLabel>), RemoveLabelResponse(Response<RemoveLabel>),
        AddAssigneesRequest(Request<AddAssignees>), AddAssigneesResponse(Response<AddAssignees>),
        RemoveAssigneesRequest(Request<RemoveAssignees>), RemoveAssigneesResponse(Response<RemoveAssignees>),
        MergePullRequestRequest(Request<MergePullRequest>), MergePullRequestResponse(Response<MergePullRequest>),
        UpdateBranchRequest(Request<UpdateBranch>), UpdateBranchResponse(Response<UpdateBranch>),
        EnableAutoMergeRequest(Request<EnableAutoMerge>), EnableAutoMergeResponse(Response<EnableAutoMerge>),
        DisableAutoMergeRequest(Request<DisableAutoMerge>), DisableAutoMergeResponse(Response<DisableAutoMerge>),
        ReadChecksRequest(Request<ReadChecks>), ReadChecksResponse(Response<ReadChecks>),
        Awaited(ChecksAwaited), Concluded(ChecksConcluded),
        Failing(CheckReadsFailing), Recovered(CheckReadsRecovered),
        ReadyRequest(Request<MarkReady>), ReadyResponse(Response<MarkReady>),
    }
}

#[test]
fn applications_can_record_custom_and_builtin_messages() -> Result<(), Box<dyn core::error::Error>>
{
    let custom = Custom {
        repo: Repository {
            owner: "octo".into(),
            name: "widgets".into(),
        },
    };
    let request = Messages::CustomRequest(Access::full().request(custom)?);
    let response = Messages::CustomResponse(Response(Ok(42)));
    assert!(serde_json::to_string(&request)?.contains("widgets"));
    assert_eq!(
        serde_json::to_value(response)?,
        json!({"CustomResponse":{"Ok":42}})
    );

    let body = json!({"data": "private repository contents"});
    let call = HttpCall::post("/graphql", body.clone());
    let answer = HttpAnswer::new(200, body);
    assert!(!format!("{call:?}").contains("private repository contents"));
    assert!(!format!("{answer:?}").contains("private repository contents"));

    Ok(())
}

/// Records a Request and one Response, and checks what each recording shows.
macro_rules! recorded {
    ($operation:expr, $request:ident, $shown:expr, $response:ident($answer:expr), $result:expr) => {{
        let request = Access::full().request($operation)?;
        let recorded = serde_json::to_value(Messages::$request(request))?;
        let pointer = concat!("/", stringify!($request), "/operation");
        let operation = recorded.pointer(pointer).ok_or("no operation")?;
        assert_eq!(operation.pointer("/repo/name"), Some(&json!("widgets")));
        for (name, value) in $shown.as_object().ok_or("no fields")? {
            assert_eq!(operation.get(name), Some(value), "{name}");
        }
        let response = serde_json::to_value(Messages::$response(Response($answer)))?;
        assert_eq!(response, json!({ stringify!($response): $result }));
    }};
}

#[test]
fn every_operation_records_its_request_and_response() -> Result<(), Box<dyn core::error::Error>> {
    let repo = || Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    };
    let users = || vec!["mona".into()];
    let teams = || vec!["core".into()];
    let number = 3;
    let limit = 5;

    let nothing = json!({"Ok":{"items":[], "more":true}});
    let shifted = json!({"Err":{"Operation":"Shifted"}});
    recorded!(
        ListPullRequests {
            repo: repo(),
            state: StateFilter::Open,
            head: Some("change".into()),
            base: None,
            limit
        },
        ListPullRequestsRequest,
        json!({"state":"Open", "head":"change", "base":null, "limit":5}),
        ListPullRequestsResponse(Err(Failure::Operation(ListRefusal::Shifted))),
        shifted
    );
    let commit = PullRequestCommit {
        sha: "aaa".into(),
        url: "u".into(),
        message: "m".into(),
        author: Some(Account {
            login: "mona".into(),
            id: 1,
        }),
    };
    recorded!(
        ListCommits {
            repo: repo(),
            number,
            limit
        },
        ListCommitsRequest,
        json!({"number":3, "limit":5}),
        ListCommitsResponse(Ok(Listed {
            items: vec![commit],
            more: false
        })),
        json!({"Ok":{"items":[{"sha":"aaa", "url":"u", "message":"m",
            "author":{"login":"mona", "id":1}}], "more":false}})
    );
    recorded!(
        ListReviews {
            repo: repo(),
            number,
            limit
        },
        ListReviewsRequest,
        json!({"number":3, "limit":5}),
        ListReviewsResponse(Ok(Listed {
            items: vec![],
            more: true
        })),
        nothing
    );
    recorded!(
        ListComments {
            repo: repo(),
            number,
            limit
        },
        ListCommentsRequest,
        json!({"number":3, "limit":5}),
        ListCommentsResponse(Ok(Listed {
            items: vec![],
            more: true
        })),
        nothing
    );
    recorded!(
        ListReviewComments {
            repo: repo(),
            number,
            limit
        },
        ListReviewCommentsRequest,
        json!({"number":3, "limit":5}),
        ListReviewCommentsResponse(Ok(Listed {
            items: vec![],
            more: true
        })),
        nothing
    );

    recorded!(
        ReadChecks {
            repo: repo(),
            number
        },
        ReadChecksRequest,
        json!({"number":3}),
        ReadChecksResponse(Err(Failure::Operation(ReadChecksRefusal::Shifted))),
        shifted
    );

    let refused = |refusal: serde_json::Value| json!({"NotDone":{"Operation":refusal}});
    recorded!(
        EditPullRequest {
            repo: repo(),
            number,
            title: Some("t".into()),
            body: None
        },
        EditPullRequestRequest,
        json!({"title":"t", "body":null}),
        EditPullRequestResponse(not_done(EditRefusal::NothingToChange)),
        refused(json!("NothingToChange"))
    );
    recorded!(
        ChangeBase {
            repo: repo(),
            number,
            base: "next".into()
        },
        ChangeBaseRequest,
        json!({"base":"next"}),
        ChangeBaseResponse(not_done(ChangeBaseRefusal::NotOpen)),
        refused(json!("NotOpen"))
    );
    recorded!(
        ClosePullRequest {
            repo: repo(),
            number
        },
        ClosePullRequestRequest,
        json!({"number":3}),
        ClosePullRequestResponse(not_done(CloseRefusal::Merged)),
        refused(json!("Merged"))
    );
    recorded!(
        ReopenPullRequest {
            repo: repo(),
            number
        },
        ReopenPullRequestRequest,
        json!({"number":3}),
        ReopenPullRequestResponse(not_done(ReopenRefusal::NotReopenable {
            reason: "gone".into()
        })),
        refused(json!({"NotReopenable":{"reason":"gone"}}))
    );
    recorded!(
        ConvertToDraft {
            repo: repo(),
            number
        },
        ConvertToDraftRequest,
        json!({"number":3}),
        ConvertToDraftResponse(not_done(ConvertToDraftRefusal::AlreadyDraft)),
        refused(json!("AlreadyDraft"))
    );

    let comment = DraftComment {
        path: "a.rs".into(),
        body: "why?".into(),
        line: 9,
        side: Side::Right,
        start: Some((4, Side::Left)),
    };
    let shown = json!({"head_sha":"aaa", "body":"text", "bot_id":7, "comments":[
        {"path":"a.rs", "body":"why?", "line":9, "side":"Right", "start":[4, "Left"]}]});
    macro_rules! review {
        ($operation:ident, $request:ident, $response:ident($answer:expr), $result:expr) => {
            recorded!(
                $operation {
                    repo: repo(),
                    number,
                    head_sha: "aaa".into(),
                    body: "text".into(),
                    comments: vec![comment.clone()],
                    bot_id: 7
                },
                $request,
                shown,
                $response($answer),
                $result
            )
        };
    }
    let posted = PostedReview {
        id: 2,
        url: "u".into(),
    };
    review!(
        ApprovePullRequest,
        ApprovePullRequestRequest,
        ApprovePullRequestResponse(WriteAnswer::Done(posted)),
        json!({"Done":{"id":2, "url":"u"}})
    );
    review!(
        RequestChanges,
        RequestChangesRequest,
        RequestChangesResponse(not_done(ReviewRefusal::HeadMoved { head: "bbb".into() })),
        refused(json!({"HeadMoved":{"head":"bbb"}}))
    );
    review!(
        SubmitCommentReview,
        SubmitCommentReviewRequest,
        SubmitCommentReviewResponse(WriteAnswer::Unknown),
        json!("Unknown")
    );

    recorded!(
        RequestReviewers {
            repo: repo(),
            number,
            users: users(),
            teams: teams()
        },
        RequestReviewersRequest,
        json!({"users":["mona"], "teams":["core"]}),
        RequestReviewersResponse(not_done(RequestReviewersRefusal::NotRequested {
            users: users(),
            teams: vec![]
        })),
        refused(json!({"NotRequested":{"users":["mona"], "teams":[]}}))
    );
    recorded!(
        RemoveReviewerRequests {
            repo: repo(),
            number,
            users: users(),
            teams: teams()
        },
        RemoveReviewerRequestsRequest,
        json!({"users":["mona"], "teams":["core"]}),
        RemoveReviewerRequestsResponse(not_done(RemoveReviewersRefusal::StillRequested {
            users: vec![],
            teams: teams()
        })),
        refused(json!({"StillRequested":{"users":[], "teams":["core"]}}))
    );
    recorded!(
        AddLabels {
            repo: repo(),
            number,
            labels: vec!["bug".into()]
        },
        AddLabelsRequest,
        json!({"labels":["bug"]}),
        AddLabelsResponse(not_done(AddLabelsRefusal::NoSuchLabels {
            labels: vec!["bug".into()]
        })),
        refused(json!({"NoSuchLabels":{"labels":["bug"]}}))
    );
    recorded!(
        RemoveLabel {
            repo: repo(),
            number,
            label: "bug".into()
        },
        RemoveLabelRequest,
        json!({"label":"bug"}),
        RemoveLabelResponse(not_done(RemoveLabelRefusal::NotPresent)),
        refused(json!("NotPresent"))
    );
    recorded!(
        AddAssignees {
            repo: repo(),
            number,
            users: users()
        },
        AddAssigneesRequest,
        json!({"users":["mona"]}),
        AddAssigneesResponse(not_done(AddAssigneesRefusal::NotAssigned {
            users: users()
        })),
        refused(json!({"NotAssigned":{"users":["mona"]}}))
    );
    recorded!(
        RemoveAssignees {
            repo: repo(),
            number,
            users: users()
        },
        RemoveAssigneesRequest,
        json!({"users":["mona"]}),
        RemoveAssigneesResponse(WriteAnswer::Done(())),
        json!({"Done":null})
    );

    recorded!(
        MergePullRequest {
            repo: repo(),
            number,
            head_sha: "aaa".into(),
            methods: vec![MergeMethod::Squash],
            commit_title: Some("t".into()),
            commit_message: None,
            workflow_changes: WorkflowChanges::Refuse
        },
        MergePullRequestRequest,
        json!({"head_sha":"aaa", "methods":["Squash"], "commit_title":"t",
            "commit_message":null, "workflow_changes":"Refuse"}),
        MergePullRequestResponse(not_done(MergeRefusal::ChangesWorkflows { files: vec![] })),
        refused(json!({"ChangesWorkflows":{"files":[]}}))
    );
    recorded!(
        UpdateBranch {
            repo: repo(),
            number,
            head_sha: "aaa".into()
        },
        UpdateBranchRequest,
        json!({"number":3, "head_sha":"aaa"}),
        UpdateBranchResponse(WriteAnswer::Done(UpdatedBranch {
            head_sha: "bbb".into()
        })),
        json!({"Done":{"head_sha":"bbb"}})
    );
    recorded!(
        EnableAutoMerge {
            repo: repo(),
            number,
            head_sha: "aaa".into(),
            methods: vec![MergeMethod::Merge],
            commit_title: None,
            commit_message: None,
            workflow_changes: WorkflowChanges::Allow
        },
        EnableAutoMergeRequest,
        json!({"methods":["Merge"], "workflow_changes":"Allow"}),
        EnableAutoMergeResponse(not_done(EnableAutoMergeRefusal::AlreadyOn {
            method: MergeMethod::Rebase
        })),
        refused(json!({"AlreadyOn":{"method":"Rebase"}}))
    );
    recorded!(
        DisableAutoMerge {
            repo: repo(),
            number
        },
        DisableAutoMergeRequest,
        json!({"number":3}),
        DisableAutoMergeResponse(not_done(DisableAutoMergeRefusal::AlreadyOff)),
        refused(json!("AlreadyOff"))
    );
    Ok(())
}

fn not_done<T, F>(refusal: F) -> WriteAnswer<T, F> {
    WriteAnswer::NotDone(Failure::Operation(refusal))
}

#[test]
fn waits_record_what_they_asked_and_how_they_ended() -> Result<(), serde_json::Error> {
    let repo = Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    };
    let wait = ChecksAwaited::new(repo, 3, "aaa").with_limit_ms(5);
    assert_eq!(
        serde_json::to_value(Messages::Awaited(wait))?,
        json!({"Awaited":{"repo":{"owner":"octo", "name":"widgets"}, "number":3,
            "head_sha":"aaa", "limit_ms":5}})
    );
    let status = CommitStatus {
        context: "deploy".into(),
        creator: None,
        state: CheckState::Finished(CheckResult::Failure),
    };
    let counted = StateCount {
        state: CheckState::Unknown("odd".into()),
        count: 2,
    };
    let refused = Conclusion::Refused(DidNotPass::Checks {
        refusing: vec![JudgedCheck::Status(status)],
        tally: Tally {
            counts: vec![counted],
            ignored: 4,
            superseded_runs: 1,
        },
    });
    assert_eq!(
        serde_json::to_value(Messages::Concluded(ChecksConcluded(refused)))?,
        json!({"Concluded":{"Refused":{"Checks":{
            "refusing":[{"Status":{"context":"deploy", "creator":null, "state":{"Finished":"Failure"}}}],
            "tally":{"counts":[{"state":{"Unknown":"odd"}, "count":2}],
                "ignored":4, "superseded_runs":1}}}}})
    );
    let last_look = Some(LastLook::NotYet(NotPassedYet::NoSuccess(
        NoSuccess::NoChecks,
    )));
    let ended = ChecksConcluded(Conclusion::TimeRanOut { last_look });
    assert_eq!(
        serde_json::to_value(Messages::Concluded(ended))?,
        json!({"Concluded":{"TimeRanOut":{"last_look":{"NotYet":{"NoSuccess":"NoChecks"}}}}})
    );
    Ok(())
}
