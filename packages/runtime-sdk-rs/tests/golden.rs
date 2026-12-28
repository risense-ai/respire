#![cfg(test)]

use respire_runtime_sdk::types::{
    CandidateReviewProblem, MemoryCandidatesRequest, MemoryCandidatesResponse, MemoryItem,
    ModelCatalogResponse, OperationEvent, ProblemDetails,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

fn assert_roundtrip<T: Serialize + DeserializeOwned>(fixture: &str) {
    let original: Value = serde_json::from_str(fixture).expect("valid golden JSON");
    let data =
        serde_json::from_value::<T>(original.clone()).expect("golden matches generated type");
    assert_eq!(
        serde_json::to_value(data).expect("generated type serializes"),
        original
    );
}

#[test]
fn explicit_library_creation() {
    use respire_runtime_sdk::types::{
        CreateLocalLibraryResponse, HealthResponse, LocalLibraryDestination,
    };
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../test-cases/fixtures/runtime-library-create.json"
    ))
    .expect("valid creation fixture");
    assert_roundtrip::<HealthResponse>(&fixture["health"].to_string());
    assert_roundtrip::<LocalLibraryDestination>(&fixture["destination"].to_string());
    assert_roundtrip::<CreateLocalLibraryResponse>(&fixture["created"].to_string());
}

#[test]
fn round_trips_contract_fixtures() {
    use respire_runtime_sdk::types::HealthResponse;
    assert_roundtrip::<HealthResponse>(include_str!(
        "../../../contracts/runtime-api/fixtures/health-legacy.json"
    ));
    assert_roundtrip::<HealthResponse>(include_str!(
        "../../../contracts/runtime-api/fixtures/health-readiness.json"
    ));
    assert_roundtrip::<ProblemDetails>(include_str!(
        "../../../contracts/runtime-api/fixtures/problem-details.json"
    ));
    assert_roundtrip::<OperationEvent>(include_str!(
        "../../../contracts/runtime-api/fixtures/operation-event.json"
    ));
    assert_roundtrip::<MemoryItem>(include_str!(
        "../../../contracts/runtime-api/fixtures/memory-item.json"
    ));
    assert_roundtrip::<ModelCatalogResponse>(include_str!(
        "../../../contracts/runtime-api/fixtures/model-catalog-response.json"
    ));
}

#[test]
fn optional_nullable_memory_field_preserves_all_three_wire_states() {
    let raw = include_str!("../../../contracts/runtime-api/fixtures/memory-item.json");
    let mut source: Value = serde_json::from_str(raw).expect("valid fixture");
    let null = serde_json::from_value::<MemoryItem>(source.clone()).expect("valid null");
    assert_eq!(null.parent_id, Some(None));
    let object = source.as_object_mut().expect("fixture object");
    object.remove("parent_id");
    let absent = serde_json::from_value::<MemoryItem>(source.clone()).expect("valid absence");
    assert_eq!(absent.parent_id, None);
    assert_eq!(serde_json::to_value(absent).expect("serializable"), source);
    source["parent_id"] = Value::String("parent-example".into());
    let present = serde_json::from_value::<MemoryItem>(source.clone()).expect("valid string");
    assert_eq!(present.parent_id, Some(Some("parent-example".into())));
    assert_eq!(serde_json::to_value(present).expect("serializable"), source);
}

#[test]
fn candidates_pagination_fields_round_trip() {
    assert_roundtrip::<MemoryCandidatesRequest>(
        r#"{"content":"draft","cursor":"cur-1","limit":20,"space_id":"main"}"#,
    );
    assert_roundtrip::<MemoryCandidatesResponse>(
        r#"{"limit":20,"merge":[{"entry":{"id":"m-1"},"score":0.82}],"next_cursor":"cur-2","parent":[],"retrieval_revision":42,"total_candidates":25,"truncated":true}"#,
    );
    assert_roundtrip::<CandidateReviewProblem>(
        r#"{"candidates":{"limit":20,"merge":[{"entry":{"id":"m-1"},"score":0.82}],"next_cursor":"cur-2","parent":[],"retrieval_revision":42,"total_candidates":25,"truncated":true},"code":"candidate_review_required","detail":"Qualifying merge or parent candidates must be read before creating a new important memory.","limit":20,"next_cursor":"cur-2","retrieval_revision":42,"retryable":false,"status":422,"title":"Candidate review required","total_candidates":25,"truncated":true,"type":"https://respire.dev/problems/candidate-review-required"}"#,
    );
}
