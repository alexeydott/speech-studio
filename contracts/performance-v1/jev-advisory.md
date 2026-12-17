# Assisted audition advisory (optional)

Jev is a separate listening aid for an already saved generated acting candidate
with a fresh, existing neighbors-comparison receipt. It never creates a render,
comparison, candidate, recommendation binding, approval, model installation
or persisted Director annotation. Ordinary recognition and K7 remain separate.

The editor can explicitly schedule `POST /projects/{pid}/performance/evidence`
using its existing scoped editor headers, `request_id`, `expected_revision`,
block and plan IDs, candidate and approved/reference take numbers, neighbors
mode, fingerprint and comparison, and `restored_proof` when applicable.
Supply `view:"assisted"` and `advisory:"jev"` or `"jev_auto"`. Do **not**
supply `selection` or `confirmed`. Never send this from a blind A/B view or
unblind an existing comparison. The server uses a non-adopting comparison
identity and returns an Analyze job ID. Existing editor replay applies;
a single comparison permits one advisory run per editor. Retrying an exact
transport request uses the same UUID; do not loop or start a new workflow
on decline. A private line session cannot ask for a saved-audition advisory.

The terminal result contains `advisory`: model/engine and question version,
mode, a status (evaluated, partial, unavailable, not applicable), and any
valid pronunciation and transition decisions. The helpers require the
fixed question's labels and coherent numeric class probabilities and strip
free text, paths and invented time offsets. The pronunciation window is the
first up-to-24 seconds of the real kept candidate, identified by block/take.
A join window shows the left/right block and take IDs and actual montage
bounds/boundary in seconds. The backend supplies those coordinates. Unknown
or mixed spoken language does not produce a pronunciation verdict. Complex,
nonadjacent, interrupted, or private/raw audio never gets a Jev join verdict.

Only explicitly opted-in assisted reviews may request `jev_auto`. It is
off by default and abstains before Jev without existing strict ASR text QC.
It produces a categorical listening shortlist for that exact context, not an
automatic ranking across voices/projects, a numeric score, or an approval.
It ignores accent for shortlisting, surfaces concrete clarity/transition
concerns, and distinguishes missing output from insufficient evidence.
No candidate is automatically activated, approved, replaced or re-rendered.
