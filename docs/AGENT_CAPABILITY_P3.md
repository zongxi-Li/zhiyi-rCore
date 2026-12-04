# P3 Capability ABI v1

Baseline: GitHub main c0d7d8f29dd4544a65c2fcb06e569cb78dc11e97. The baseline gates Domain query-by-ID and release by the creator PCB, exposes ABI 4000-4004, recycles PIDs, and has a generation field with no user-facing transition. P3 preserves those calls and existing Domain state transitions.

A CapabilitySpace is the kernel-assigned process instance. Threads share it. Fork starts an empty space and exec preserves it. Handles are positive kernel-issued IDs resolved against the caller's space. PID is for target lookup only. Delegation takes both PID and the target's instance and rechecks both against the live PCB and current Domain. The single-core kernel serializes checks and operations with interrupt masking.

The first resource type is AgentDomain (1), with resource ID equal to the Domain ID. Rights are QUERY_DOMAIN (bit 0), DELEGATE (bit 1), and ROTATE_DOMAIN (bit 2). The live Domain owner can mint a root with a nonzero lease up to 60 seconds. Descendants must stay within their parent's rights, expiry, Domain and generation. Maximum delegation depth is 4. Authorization intersects rights and lease deadlines across all ancestors. Removing DELEGATE from an ancestor invalidates its descendants, as does revoking it. A process exit invalidates the grants held by that process and their descendants. Domain deletion reclaims its grants. The manager bounds retained records to 1024 and can reclaim revoked, expired or obsolete records when capacity is exhausted.

## Syscall 4100

Arguments are version (1), operation and a pointer to an input record. The record is eight little-endian u64 values, in order: handle, domain_id, generation, rights, lease_ms, target_pid, target_instance, output. Unused fields are ignored. lease_ms is relative to monotonic kernel time and the expiry boundary is exclusive. Output pointers are only used in read operations, with a checked whole-buffer copy.

| Op | Name | Input | Result |
|---|---|---|---|
| 0 | Create | domain_id, generation, rights, lease_ms | Root handle, owner only |
| 1 | Info | handle, output | Write v1 CapabilityInfo |
| 2 | Delegate | handle, rights, lease_ms, target_pid, target_instance | Handle in the target space |
| 3 | Restrict | handle, rights, lease_ms | Shrink rights and optionally shorten lease. Zero lease keeps its current effective expiry |
| 4 | Revoke | handle | Revoke own grant and invalidate descendants |
| 5 | QueryDomain | handle, domain_id, generation, output | Write existing 64-byte AgentDomainInfo after QUERY_DOMAIN authorization |
| 6 | Subject | domain_id, target_pid | Resolve live same-domain target instance. Available to owner or a current member |
| 7 | Next | handle (exclusive lower bound) | Next live handle in the caller's space, or ENOENT |
| 8 | Rotate | handle, domain_id, generation | Rotate the active Domain epoch. A zero handle uses owner authority. Otherwise require ROTATE_DOMAIN. Existing members are rebound and old grants become stale |

CapabilityInfo is eight u64 fields: ABI version, capability_id, domain_id, generation, rights, resource_type, resource_id, lease_expiry_ms, followed by delegation_depth and revoked as u32. It is 72 bytes and 8-byte aligned. Info returns metadata for valid grants. ENOENT means absent or foreign handle or missing Domain. EACCES means insufficient authority or incorrect Domain. ETIMEDOUT means expired. ECANCELED means revoked or ancestor revoked. ESTALE means generation or target instance mismatch. EALREADY means repeated revocation while the record remains. EINVAL means malformed version, operation, rights or lease. EOVERFLOW means excessive depth or exhausted counters. ENOSPC means the bounded manager cannot admit a grant. ENOMEM means record allocation failed. EFAULT means invalid user memory.

Existing 4004 remains owner-only. A Worker uses operation 5 to obtain the same by-ID snapshot with explicit permission. It can use operation 8 to rotate the current epoch only with the separate ROTATE_DOMAIN right. The successful rotation invalidates the grant used to authorize it. The design does not grant access to process memory, IPC, files or scheduler controls.
