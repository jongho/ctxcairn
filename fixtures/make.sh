#!/usr/bin/env bash
# Builds the fixture repository for tests:  fixtures/make.sh <empty folder>
#
# Gathers into one repository the shapes read features tend to get wrong — octopus merges, orphan branches,
# renames, CRLF, no newline at end of file, Hangul paths, CP949 files, binaries, empty files,
# LFS pointers, tags. Dates and authors are fixed so the same commit ids come out every time.
set -euo pipefail

dir="$1"
mkdir -p "$dir"
cd "$dir"

# Keep the user's global config (signing, hooks, line-ending conversion) from changing the result.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME="Hana Kim" GIT_AUTHOR_EMAIL="hana@example.test"
export GIT_COMMITTER_NAME="Duri Lee" GIT_COMMITTER_EMAIL="duri@example.test"

git init -q -b main .
git config core.autocrlf false
git config commit.gpgsign false
git config core.quotepath false
# The app uses the user's global config as is. Override it with repository config so tests aren't affected.
git config user.name "Hana Kim"
git config user.email "hana@example.test"
git config core.hooksPath .git/hooks
git config core.fsmonitor false

clock=1700000000
commit() {
  clock=$((clock + 3600))
  GIT_AUTHOR_DATE="$clock +0900" GIT_COMMITTER_DATE="$clock +0900" git commit -q --allow-empty "$@"
}

# 1. First commit — files of several kinds
printf 'fn main() {\n    println!("hello");\n}\n' > main.rs
printf 'one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n' > numbers.txt
printf 'alpha\r\nbeta\r\ngamma\r\n' > crlf.txt
printf 'no newline at end' > no-eol.txt
: > empty.txt
printf '\x00\x01\x02binary\x00data' > blob.bin
mkdir -p 문서
printf '# 한글 경로\n\n내용\n' > 문서/읽어보기.md
git add -A
commit -m "첫 커밋: 여러 종류의 파일"

# 2. Line edits, trailing-newline changes, CRLF line edits
printf 'one\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\n' > numbers.txt
printf 'alpha\r\nBETA\r\ngamma\r\n' > crlf.txt
printf 'no newline at end\nnow with one more line' > no-eol.txt
git add -A
commit -m "Edit lines, CRLF and missing final newline"

# 3. feature branch — a rename and a CP949 file
git checkout -q -b feature/rename
git mv numbers.txt digits.txt
printf 'one\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n' > digits.txt
printf '// \xc1\xd6\xbc\xae: \xbb\xe7\xbf\xeb\xc0\xda \xc1\xa4\xc0\xc7 \xc5\xd7\xc0\xcc\xba\xed\nint value = 1;\n' > legacy.c
git add -A
commit -m "Rename numbers.txt and add a CP949 source file"

# 4. main moves ahead separately
git checkout -q main
printf 'fn main() {\n    println!("hello, ctxcairn");\n}\n\nfn helper() -> u32 {\n    42\n}\n' > main.rs
printf 'filled now\n' > empty.txt
git add -A
commit -m "main: grow main.rs and fill the empty file"

# 5. Merge
clock=$((clock + 3600))
GIT_AUTHOR_DATE="$clock +0900" GIT_COMMITTER_DATE="$clock +0900" git merge -q --no-ff feature/rename -m "Merge branch 'feature/rename'" >/dev/null

# 6. octopus merge — three branches
for n in a b c; do
  git checkout -q -b "topic/$n" main
  printf 'topic %s\n' "$n" > "topic-$n.txt"
  git add -A
  commit -m "topic $n"
done
git checkout -q main
clock=$((clock + 3600))
GIT_AUTHOR_DATE="$clock +0900" GIT_COMMITTER_DATE="$clock +0900" git merge -q --no-ff topic/a topic/b topic/c -m "Octopus merge of three topics" >/dev/null
git tag v0.1.0

# 7. Deletion, binary change, LFS pointer
git rm -q topic-b.txt
printf '\x00\x01\x02binary\x00DATA\x03' > blob.bin
printf 'version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 123456789\n' > big.psd
git add -A
commit -m "Delete a file, change a binary, add an LFS pointer"

# 8. Orphan branch — a different root
git checkout -q --orphan pages
git rm -q -rf .
printf '<h1>pages</h1>\n' > index.html
git add -A
commit -m "pages: 다른 뿌리에서 시작한 브랜치"
git checkout -q main

# 9. An annotated tag, and a fake remote ref not on any branch
GIT_COMMITTER_DATE="$clock +0900" git tag -a v0.2.0 -m "두 번째 태그"
git update-ref refs/remotes/origin/main HEAD~1
