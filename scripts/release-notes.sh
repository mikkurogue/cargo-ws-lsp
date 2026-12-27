#!/bin/sh
# Release notes for TAG: the pull requests and the commits since the previous
# tag, each with its author. Needs `gh` (authenticated) and a full clone.
#
#   scripts/release-notes.sh 0.2.0 > notes.md
#
# GITHUB_REPOSITORY (owner/name) is set in GitHub Actions; locally it falls
# back to the repository `gh` sees.

set -eu

tag="${1:?usage: release-notes.sh TAG}"
repo="${GITHUB_REPOSITORY:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}"
prev="$(git describe --tags --abbrev=0 "$tag^" 2>/dev/null || true)"

# Pull requests, in GitHub's format: "* Title by @author in #12", plus
# first-time contributors and a compare link.
if [ -n "$prev" ]; then
    prs="$(gh api "repos/$repo/releases/generate-notes" -f tag_name="$tag" \
        -f previous_tag_name="$prev" --jq .body)"
    range="$prev...$tag"
    commits_api="repos/$repo/compare/$range"
    commits_jq='.commits[]'
else
    prs="$(gh api "repos/$repo/releases/generate-notes" -f tag_name="$tag" --jq .body)"
    range="$tag"
    commits_api="repos/$repo/commits?sha=$tag&per_page=100"
    commits_jq='.[]'
fi

# Commits, oldest first, merge commits left out (their PRs are listed above).
# The GitHub login when the author's email is linked to an account, else
# the git author name.
commits="$(gh api --paginate "$commits_api" --jq "$commits_jq
    | select((.parents | length) < 2)
    | \"- \(.commit.message | split(\"\n\")[0]) ([\`\(.sha[0:7])\`](\(.html_url)))\"
      + (if .author.login then \" by @\(.author.login)\" else \" by \(.commit.author.name)\" end)")"
if [ -z "$prev" ]; then
    # The commits endpoint lists newest first.
    commits="$(printf '%s\n' "$commits" | awk '{ l[NR] = $0 } END { for (i = NR; i > 0; i--) print l[i] }')"
fi

cat <<EOF
## Install

\`\`\`sh
curl -fsSL https://raw.githubusercontent.com/$repo/master/install.sh | sh -s -- --version $tag
\`\`\`

Windows (PowerShell):

\`\`\`powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/$repo/master/install.ps1))) -Version $tag
\`\`\`

The installer checks the archive against its \`.sha256\` before installing. All
checksums are in \`SHA256SUMS\`.

$prs

## Commits

$(if [ -n "$commits" ]; then printf '%s\n' "$commits"; else echo "_No commits._"; fi)
EOF
