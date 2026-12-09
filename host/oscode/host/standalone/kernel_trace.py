"""Bounded, content-free Guest evidence for the conversation trace panel."""

from typing import Any


_FIELDS = (
    "request_id", "boot_id", "bridge_pid", "pid", "primary_pid", "instance",
    "domain_id", "generation", "state", "status", "exit_code", "file_id",
    "handle", "bytes_read", "bytes_written", "context_sequence", "sequence",
    "tool_id", "tool_name", "errno", "version", "timestamp_ms", "match_count",
    "worker_context_sequence", "lease_ms", "rights",
)


def kernel_trace_evidence(output: dict[str, Any]) -> dict[str, Any]:
    def project(record: dict[str, Any]) -> dict[str, Any]:
        return {
            key: (value[:160] if isinstance(value, str) else value)
            for key in _FIELDS
            if (value := record.get(key)) is not None
            and type(value) in (str, int, bool)
        }

    evidence = project(output)
    receipt = output.get("receipt")
    if isinstance(receipt, dict):
        evidence["worker_receipt"] = project(receipt)
    return evidence
