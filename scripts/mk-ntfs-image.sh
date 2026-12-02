set -e
export DEBIAN_FRONTEND=noninteractive
which mkntfs >/dev/null || (apt-get update -qq && apt-get install -y -qq ntfs-3g >/dev/null)
cd /tmp && rm -f t.img && truncate -s 64M t.img
mkntfs -F -Q -q -L TESTE t.img
mkdir -p /mnt/nt && ntfs-3g t.img /mnt/nt
mkdir -p "/mnt/nt/Users/Ana/Documentos" /mnt/nt/Projetos/src
echo "olá mundo" > "/mnt/nt/Users/Ana/Documentos/Relatório Final.txt"
head -c 300000 /dev/urandom > /mnt/nt/Projetos/grande.bin
for i in $(seq 1 1500); do echo $i > /mnt/nt/Projetos/src/arquivo_$i.rs; done
umount /mnt/nt
cp t.img /mnt/e/projetos/buscaultra/target/ntfs-test/t.img
echo DONE
