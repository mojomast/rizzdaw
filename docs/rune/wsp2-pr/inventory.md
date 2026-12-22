# PR census · 2026-12-22 UTC

Compared with engineering C `d39538b44cc913beba730eb5e9d3db0e0bec5e92`, not the documentation tip `8166faf3b320c7528145ac7c9ac60f3b7be894cb`. Opening refresh 21:25–29. All 14 REST heads agreed with advertised `refs/pull/*/head`; same-repo contributor branches agreed too. Six open non-drafts, three open drafts, five merged, zero closed unmerged. No new PR since #16. Git objects, rather than rendered compare pages, are the source of file and ancestry counts.

|PR|Source owner / head ref|Exact head|PR base ref @ observed SHA prefix|
|---|---|---|---|
|1|mojomast `docs/parallel-core-execution-87da6e9`|`a9f1041102e498b6cebcd6c1bb2aea9e654addbc`|main `87da6e94bf`|
|2|mojomast `plan/next-level`|`8894eafd8ac2830c431405e7fe93adfad6eb8871`|main `745e4ab7b9`|
|3|mojomast `plan/routing-mixer`|`ae67b07af60a8efeef2b69b67cc0953c29a5927e`|plan/next-level `8894eafd8a`|
|4|mojomast `task/forge-aa-warps`|`9167fd1ae379b8f2e4ef4c116eaf1c623f2f0d69`|preview/next-level-nl1 `800e9fbf20`|
|5|mojomast `docs/nl-agent-acceptance-report`|`0d47be0f2d3776e6caf17d6fa84cb4eb004ac317`|main `745e4ab7b9`|
|6|Forge `task/forge-plugin`|`58928671b545c8c96e45cdf6520fa29d80f4881e`|task/windows-rune-nl1 `5cf93be538`|
|7|mojomast `docs/dedicated-windows-verification`|`23ace27e9bb7c2f52fcb9fc8d65970cfefa3d063`|main `745e4ab7b9`|
|8|Shared `task/forge-shared-ui`|`bbb079b3c9d9d23f53988a9770041bfadaa1685e`|task/windows-rune-nl1 `123a8ebca3`|
|9|Release `devin/1797532361-release-engineering-091`|`f7cb5bae96bd30c31600e78daebf3c5757d841e3`|preview/next-level-nl1 `405340f3e6`|
|10|mojomast `docs/studio-public-092`|`bfcfbe118a159d7e52c52484547a34790e979db1`|main `745e4ab7b9`|
|11|mojomast `release/092-stable`|`7721f26eb6d157f4734c116b615dc0d7aebfe483`|main `4f7e4eea05`|
|12|Mac Forge `task/mac-native-forge`|`9d08adbae3dfebdafb48c0ba75bb62d07c0806b8`|task/macos-forge `e2ce5f7dfd`|
|13|Mac Studio `task/mac-native-studio`|`db39b66d5d61e41d9d8bf00b2b75942fad1253a7`|task/macos-studio `ff0e4bff0b`|
|16|awknode/rizzdaw `task/awk-rune-controls-093`|`a16145164fa68ca7c5372486bb5929a8bca575b8`|task/studio-workspace-093 `cda06584c3`|

#6/8/9/12/13 were opened by `devin-ai-integration[bot]`; roles identify the workstream, not exclusive authorship. Closed bases are historical snapshots. Updated Dec 22 at opening: #2,6,8,9,12,13,16. #2 is still used for communication. Neither issue #14 nor #15 is a missing PR.

### Accounting

For each base B, head H: `git merge-base --all B H` and `git merge-base --all C H` each returned one result. Use each result separately if that changes. `git rev-list B..H` supplies PR commits (including merges); **in C** is their intersection with C ancestry, **outside** is all of `C..H`, including inherited divergence. `git diff --no-renames --name-only <PR merge base> H` against `git ls-tree -r H` and `git ls-tree -r C` gives **same / changed / absent** final paths by mode, type and blob. No final deletions in these ranges. A changed path may be an intentional adaptation; an absent path may be a test, moved code or evidence. Discussion counts are at initial pagination through #8:7967957469 and #9:7967871762; later receipts in [qualification](../wsp2-qualification-d39538b44.md).

|PR|PR merge base|C merge base|PR commits|in C|outside|same / changed / absent|discussion (edited)|reviews / threads|issue sources of cross-references|
|---|---|---|---:|---:|---:|---|---:|---:|---|
|1|87da6e94bf|head|1|1|0|6/0/0|0|0/0|14|
|2|745e4ab7b9|head|1|1|0|6/12/0|712 (13)|0/0|14,15|
|3|8894eafd8a|head|1|1|0|0/8/0|2|0/0|14|
|4|800e9fbf20|head|1|1|0|5/4/0|0|0/0|14|
|5|745e4ab7b9|745e4ab7b9|2|0|2|0/0/36|0|0/0|14|
|6|6196a06e7f|6196a06e7f|377|0|377|18/28/427|848 (18)|10/3|14,15|
|7|745e4ab7b9|745e4ab7b9|1|0|1|0/0/1|394 (8)|0/0|—|
|8|df0d39e4c9|03310aa3d2|422|85|337|14/32/12|870 (28)|4/1|14,15|
|9|405340f3e6|405340f3e6|459|0|459|9/4/831|1077 (10)|1/0|14,15|
|10|745e4ab7b9|head|1|1|0|13/7/0|0|1/0|—|
|11|4f7e4eea05|head|2007|2007|0|946/114/0|0|0/0|—|
|12|3dcc0c70af|6196a06e7f|2|0|384|0/0/2|2|0/0|—|
|13|ff0e4bff0b|0baab77ecf|2|0|6|0/7/0|1|0/0|—|
|16|b481754da6|b481754da6|1|0|1|0/0/10|0|0/0|15|

**3,278 memberships, 3,190 distinct PR-range commits; 1,181 distinct outside C in these ranges.** The GraphQL `commits(first:100,after:…)` connections stopped at 250 nodes even with `hasNextPage` exhausted on #6/8/9/11. Git filled 127/172/209/1,757 additional memberships; each local total matched `totalCount`, all API OIDs present. #12 and #13 inherit 382 and four further non-C ancestors respectively. The PR UI can show very different current bases from the contributor fork point.

`git cherry C H` plus stable patch IDs (`git log --no-merges --pretty=format:commit\ %H --no-renames --full-index --no-ext-diff -p` piped to `git patch-id --stable` on C and the union of heads excluding C) found five matches, all #9: `04fe39acd→59335b2ca`, `5bea5c664→6a246456f`, `99c586e62→3c96efe34`, `c70d5bef4→6d885d8c5`, `3f875b2ae→844703e15`. These concern packaging, fixtures, interchange and guidance. Neither no match nor an identical patch establishes runtime coverage. Compare the [Shared ports](shared.md) and [Mac Studio equivalents](mac-studio.md).

### Discussion, history and forks

`gh api --paginate 'repos/mojomast/rizzdaw/pulls?state=all&per_page=100'`, all pages of `issues/{n}/comments`, `pulls/{n}/reviews`, `pulls/comments`, `forks` and both forks' `branches`. GraphQL review resolution, closing issues, filtered timeline connections (cross-reference, connection, force-push and base changes) checked to cursor exhaustion. 3,906 PR discussion entries, plus [#14](https://github.com/mojomast/rizzdaw/issues/14) 293 and [#15](https://github.com/mojomast/rizzdaw/issues/15) 112. Indexed current bodies and edit metadata; targeted substantive review of handoffs, findings and corrections, not validation of every assertion or recovery of deleted text. No closing-issue links. Sixteen reviews, all COMMENTED; eight inline messages in four threads:

- #6 `4973174738` resolved queue-only preset loss; `4975833093` resolved in UI but the reply explicitly did not verify offline preset accuracy. `4986712401` **unresolved**, held voices/tails during ENV replacement. See [adapter decisions](forge.md).
- #8 `4982055438` reversed release junction drag marked resolved. [Studio regression](corrections.md) contradicts a behavioral all-clear. The earlier force-pushed `7355e68a62590bb029056911eca7728085bcd476` and replacement `cb7fb6e67d7037311a25e4e98bc4aa34c108b2fe` share parent `4b83228ba`; whole-tree diff was a comment in `control.rs` only. No displaced implementation. Its missing Studio consumer was a separate finding.
- #9 review `6398199718` was on `77ce1721`, not the final 459-commit range. #10 review `6445557037` verified public docs and historical downloads. Neither qualifies C.

Origin had 455 branches before this audit's isolated corrections, 450 unchanged vs [452-tip baseline](../wsp2-remote-audit.tsv), two advanced (integration and Windows checks), three additions (PDC, staccato and local custody), none removed. Local 674 branches/296 worktrees before those corrections; preserve [local dispositions](../wsp2-local-audit.tsv). KeyArgo's single main `3f91b696c` is in C. Of awknode's 455 heads, 453 matched by name and SHA, integration lagged at `49722120b`, and #16 was the sole novel fork tip. No additional fork PR delivery. [Previous contributor ledger](../wsp2-deliveries.md) covers branch-only tips, including the post-PR FW/UIW chains.
