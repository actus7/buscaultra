#!/usr/bin/env bash
set -eu

if ! command -v mkntfs >/dev/null || ! command -v ntfs-3g >/dev/null; then
    echo "Instale ntfs-3g para gerar a imagem de teste." >&2
    exit 1
fi

repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
work=$(mktemp -d)
mount="$work/volume"
image="$work/fixture.img"
mounted=0
cleanup() {
    if [ "$mounted" -eq 1 ]; then
        umount "$mount" || return
    fi
    rm -f -- "$image"
    rmdir -- "$mount" "$work"
}
trap cleanup EXIT

mkdir -- "$mount"
truncate -s 64M "$image"
mkntfs -F -Q -q -L TESTE "$image"
ntfs-3g "$image" "$mount"
mounted=1
mkdir -p -- "$mount/Users/Ana/Documentos" "$mount/Projetos/src"
printf 'olá mundo\n' > "$mount/Users/Ana/Documentos/Relatório Final.txt"
head -c 300000 /dev/urandom > "$mount/Projetos/grande.bin"
for i in $(seq 1 1500); do
    printf '%s\n' "$i" > "$mount/Projetos/src/arquivo_$i.rs"
done
umount "$mount"
mounted=0
mkdir -p -- "$repo/target/ntfs-test"
cp -- "$image" "$repo/target/ntfs-test/t.img"
