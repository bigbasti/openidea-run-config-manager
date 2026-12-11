#!/bin/sh
# Builds ../assets/rcm-net-relay.jar (Java 8 bytecode) from src/NetRelay.java with any JDK 9+.
set -eu
cd "$(dirname "$0")"
rm -rf target && mkdir -p target/classes
javac --release 8 -d target/classes src/NetRelay.java
printf 'Main-Class: NetRelay\n' > target/manifest.txt
jar --create --file ../assets/rcm-net-relay.jar --manifest target/manifest.txt -C target/classes .
