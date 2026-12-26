"""Build a test-only triangle lineage probe from an unmodified meshoptimizer 0.20 src directory."""
import argparse
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('src', type=Path)
    parser.add_argument('output', type=Path, help='directory for liblodtrace.so')
    args = parser.parse_args()
    header = (args.src / 'meshoptimizer.h').read_text()
    source = (args.src / 'simplifier.cpp').read_text()
    marker = 'indices[write + 0] = v0;'
    if '#define MESHOPTIMIZER_VERSION 200 ' not in header or source.count(marker) != 1:
        parser.error('expected meshoptimizer 0.20 with one index compaction site')
    # Compact triangle IDs in lockstep with the original in-place index buffer.
    source = 'extern "C" { unsigned int* lod_sources = nullptr; }\n' + source.replace(
        marker, 'lod_sources[write / 3] = lod_sources[i / 3];\n' + marker)
    args.output.mkdir(parents=True, exist_ok=True)
    subprocess.run(['c++', '-O2', '-DNDEBUG', '-shared', '-fPIC', '-I', args.src,
                    '-x', 'c++', '-', '-o', args.output / 'liblodtrace.so'],
                   input=source, text=True, check=True)


if __name__ == '__main__':
    main()
