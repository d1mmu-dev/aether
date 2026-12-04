#!/usr/bin/env python3
"""Provision the pinned Linux x86_64 CUDA runtime for the GPU image from downloaded archives.

Input: a directory holding the ONNX Runtime GPU NuGet package and the NVIDIA CUDA 12 / cuDNN 9
wheels listed in ARCHIVES (scripts/acquire-ort-gpu.sh downloads them). Every archive and every
extracted library is checked against its pinned SHA-256; nothing else is read or installed.

Output (the destination must not exist):
    <dest>/ort/    libonnxruntime.so + the shared and CUDA provider libraries  (ORT_DYLIB_PATH)
    <dest>/cuda/   the CUDA and cuDNN libraries                               (AETHER_CUDA_LIB_DIR)
    <dest>/notices/<package>/   each package's licence and notices

The library set is the one the development server runs CUDA inference with.
"""
import argparse
import hashlib
from pathlib import Path
import zipfile

ORT = "microsoft.ml.onnxruntime.gpu.linux.1.22.0.nupkg"
# archive file name -> SHA-256 of the archive
ARCHIVES = {
    ORT: "d3dabd8235b7a04a67838a3b93437420f1a709528a8d8611e08bedbb08206d1d",
    "nvidia_cublas_cu12-12.8.4.1-py3-none-manylinux_2_27_x86_64.whl":
        "8ac4e771d5a348c551b2a426eda6193c19aa630236b418086020df5ba9667142",
    "nvidia_cuda_nvrtc_cu12-12.8.93-py3-none-manylinux2010_x86_64.manylinux_2_12_x86_64.whl":
        "a7756528852ef889772a84c6cd89d41dfa74667e24cca16bb31f8f061e3e9994",
    "nvidia_cuda_runtime_cu12-12.8.90-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl":
        "adade8dcbd0edf427b7204d480d6066d33902cab2a4707dcfc48a2d0fd44ab90",
    "nvidia_cudnn_cu12-9.19.0.56-py3-none-manylinux_2_27_x86_64.whl":
        "ac6ad90a075bb33a94f2b4cf4622eac13dd4dc65cf6dd9c7572a318516a36625",
    "nvidia_cufft_cu12-11.3.3.83-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl":
        "4d2dd21ec0b88cf61b62e6b43564355e5222e4a3fb394cac0db101f2dd0d4f74",
    "nvidia_curand_cu12-10.3.9.90-py3-none-manylinux_2_27_x86_64.whl":
        "b32331d4f4df5d6eefa0554c565b626c7216f87a06a4f56fab27c3b68a830ec9",
    "nvidia_nvjitlink_cu12-12.8.93-py3-none-manylinux2010_x86_64.manylinux_2_12_x86_64.whl":
        "81ff63371a7ebd6e6451970684f916be2eab07321b73c9d244dc2b4da7f73b88",
}
ORT_LIBS = {
    "runtimes/linux-x64/native/libonnxruntime.so":
        "5ede9537894434c221de73323aa1f644967afeed6569fd570ea356a366e98ecd",
    "runtimes/linux-x64/native/libonnxruntime_providers_shared.so":
        "ebbfc73b7da61d56eba58cb3eb76caa6dcba8b3026f1d75626bb580ffe3cb69b",
    "runtimes/linux-x64/native/libonnxruntime_providers_cuda.so":
        "937e28f8d3fca43c77be9afa6795b6b600fe5bc6c97ba4e513fe05f0ee22a546",
}
ORT_NOTICES = ("LICENSE", "ThirdPartyNotices.txt")
# library file name (under nvidia/*/lib/ in some wheel) -> SHA-256
CUDA_LIBS = {
    "libcudart.so.12": "c3a75b33af334a3486d197dbd1584a2985183ba4688d237a2be5f2f679329920",
    "libcublas.so.12": "031ce6c2cbfbb9468f040527cab5c599069ce5609e73e28f87503881063eac21",
    "libcublasLt.so.12": "10b5e6631cf8115c661eb895ed1533826308b58f7956466f53d236a40c9b622c",
    "libcufft.so.11": "5c912146449614f9d73ebd1a5cb604242da6b819d94ba5b4a99272a0649f3761",
    "libcurand.so.10": "f9bea038a2703b721571fd45a299a898141fd8cb264a5912635c95116f5960fe",
    "libnvrtc.so.12": "43731e24cd89e3749826304f304e8aa11fbecf1188715271b1f5018d6212b5e6",
    "libnvrtc-builtins.so.12.8": "eccaa824230ee7858a94a3055cb01f1cb634df05d313880d0bdcf195161fcb4e",
    "libnvJitLink.so.12": "0369e6867d44b800437de4e146d72c65afc6c75adf677a15c2ecd8e6a7ac135f",
    "libcudnn.so.9": "94f44e2e8fb2d4bca8c534b14f03ef84e095376dad72a257fd854377ef0b3427",
    "libcudnn_adv.so.9": "a0b81bcbf08d179bae332c62218ed907f51f311b5fbd2156f0c0b13a6c1bcf63",
    "libcudnn_cnn.so.9": "94341125830e58eaa50b908f73f356802c5f66a60a1940efa5f6b427cc6058aa",
    "libcudnn_engines_precompiled.so.9": "5192b64e6a1c59165716bbe4517b37f0dfdfa349dfbb1772a4ba38a1e83b0b41",
    "libcudnn_engines_runtime_compiled.so.9": "d6184fc49c8e93c47440de8d63b77f7e7d5ad1e5e223b82608789fe599035d2f",
    "libcudnn_graph.so.9": "74d0007de32dd07a5a1e7a0e9d2c53cb101ac9bd7b0d5d88b63cc6e7a3691129",
    "libcudnn_heuristic.so.9": "b7051f52dea857d0c0c612865b058e538d703d35cb4fbfa066e81cbca785fda5",
    "libcudnn_ops.so.9": "282e3829ea9dd547ab02bd880e68bc96fcf06e5ac50da48b571288502467f372",
}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def write(path: Path, data: bytes, expected: str | None = None) -> None:
    if expected is not None and hashlib.sha256(data).hexdigest() != expected:
        raise SystemExit(f"SHA-256 mismatch: {path.name}")
    path.parent.mkdir(mode=0o755, parents=True, exist_ok=True)
    with path.open("xb") as out:
        out.write(data)
    path.chmod(0o644)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("archives", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    for name, digest in ARCHIVES.items():
        if sha256_file(args.archives / name) != digest:
            parser.error(f"archive SHA-256 mismatch: {name}")
    args.destination.mkdir(mode=0o755, parents=False, exist_ok=False)
    dest = args.destination

    with zipfile.ZipFile(args.archives / ORT) as nupkg:
        for member, digest in ORT_LIBS.items():
            write(dest / "ort" / Path(member).name, nupkg.read(member), digest)
        for member in ORT_NOTICES:
            write(dest / "notices" / "onnxruntime-gpu" / member, nupkg.read(member))

    found = {}
    for name in ARCHIVES:
        if name == ORT:
            continue
        package = name.split("-")[0]
        with zipfile.ZipFile(args.archives / name) as wheel:
            for member in wheel.namelist():
                path = Path(member)
                if path.parts[0] == "nvidia" and path.parent.name == "lib" and path.name in CUDA_LIBS:
                    if path.name in found:
                        raise SystemExit(f"{path.name} is in two wheels")
                    write(dest / "cuda" / path.name, wheel.read(member), CUDA_LIBS[path.name])
                    found[path.name] = package
                elif path.parent.name.endswith(".dist-info") and path.name.lower() in ("license.txt", "license"):
                    write(dest / "notices" / package / path.name, wheel.read(member))
    missing = sorted(set(CUDA_LIBS) - set(found))
    if missing:
        raise SystemExit(f"missing CUDA libraries: {', '.join(missing)}")
    print(f"ORT_DYLIB_PATH={(dest / 'ort' / 'libonnxruntime.so').resolve()}")
    print(f"AETHER_CUDA_LIB_DIR={(dest / 'cuda').resolve()}")


if __name__ == "__main__":
    main()
