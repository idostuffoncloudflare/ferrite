#!/bin/sh
# Fetch the Servo release that Ferrite builds against into ./servo and apply ./patches.
set -eu
cd "$(dirname "$0")"
tag=v0.9.0
if [ -e servo ]; then
    echo "servo/ already exists. Delete it first to fetch it again." >&2
    exit 1
fi
git clone --quiet --depth 1 --branch "$tag" --filter=blob:none --no-checkout \
    https://github.com/servo/servo.git servo
# The web platform tests are huge and not needed for building.
git -C servo sparse-checkout set --no-cone '/*' '!/tests/'
git -C servo checkout --quiet "$tag"
for patch in patches/*.patch; do
    echo "Applying $patch"
    git -C servo apply "../$patch"
done
