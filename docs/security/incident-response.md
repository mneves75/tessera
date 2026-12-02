# Responding to a compromised Tessera build or device

The repository maintainer owns incident response and the decision to resume releases. Keep
this runbook with the exact candidate's [security gate record](../../AGENTS.md) and use the
[data inventory](data-at-rest.md) to determine what the incident could have exposed.

1. Suspend installs, releases and publication from the affected device or identity. Record
   the time, affected device or account, installed version and build number, commit, and
   executable hash where they can be collected safely. Keep diagnostics private and redact
   file contents, paths that identify users, and credential values.
2. For a missing Mac or a credential compromise, act from a trusted device. The owner revokes
   affected GitHub sessions, tokens and SSH keys, and revokes the affected signing certificate
   or provider key if one was in scope. Review GitHub's account and repository activity and
   the affected AI provider's usage and access history. An exposed credential is rotated even
   if the exposed copy was later removed.
3. For a compromised build or plugin, stop using it. Preserve its version, signature and hash,
   the permission-change records, and the candidate's release proof. Check whether production
   branches, tags, assets or installed executables changed. Preserve documents, backups and
   recovery files. Replacing the executable and reviewing the user's data are separate actions.
4. Restore from a previously gated bundle whose signature, version and hash match its release
   record, using the owner's approved install path. Verify the restored version starts, opens
   a disposable fixture, and leaves existing data present. If the scope includes the Mac
   itself, use a trusted, FileVault-protected machine with a screen lock before restoring
   release access.
5. Record the affected versions, actions taken and remaining exposure in a private incident
   record. Resume distribution after the evidence has been reviewed and the exact replacement
   candidate has passed its applicable release and verification gates.
