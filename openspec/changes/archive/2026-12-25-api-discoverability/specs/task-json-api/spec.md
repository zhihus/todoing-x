# Task JSON API delta

## ADDED Requirements

### Requirement: Discover API operations from the binary

The binary MUST embed the normative v1 request and response schemas. `todoing api
--describe` MUST print every operation of the embedded request-schema operation enum
with its required args, optional args, and stable error codes, plus the request and
response envelopes. `todoing api --describe --json` MUST print the same information as
structured JSON. `--describe` MUST NOT require a store and MUST NOT emit a response
envelope.

#### Scenario: List the operations

- **WHEN** the user runs `todoing api --describe`
- **THEN** the output lists every operation of the embedded request schema
- **AND** each entry names its required args, optional args, and error codes
- **AND** the envelope fields of the request and of the success and error responses are described

#### Scenario: Emit the structured form

- **WHEN** the user runs `todoing api --describe --json`
- **THEN** stdout is one JSON object whose operations array matches the embedded schema enum
- **AND** the envelope section matches the embedded response schema

### Requirement: Keep the describe output in step with the embedded schema

Every operation of the embedded request-schema enum MUST appear in the `--describe`
output, and every described operation MUST exist in that enum; automated tests MUST
fail when the two drift apart.

#### Scenario: Detect drift

- **WHEN** the embedded schema enum and the describe output diverge
- **THEN** the automated test suite fails

### Requirement: Name known operations on an unknown operation

When a request names an operation outside the embedded schema enum, the rejection MUST
list the known operations in the error message and in `details.operations`, in addition
to the unknown name.

#### Scenario: Reject an unknown operation with a listing

- **WHEN** a client submits an operation name that is not in the embedded schema enum
- **THEN** the response carries `invalid_request` with exit code 2
- **AND** the message and `details.operations` list every known operation