"""Optional CPU helper for the ignored Rust LOD storage benchmark (meshoptimizer 0.20)."""
import ctypes as ct
import struct
import sys


def main():
    lib = ct.CDLL('libmeshoptimizer.so.2d')
    size, ptr, scalar = ct.c_size_t, ct.c_void_p, ct.c_float
    lib.meshopt_simplifyScale.argtypes = [ptr, size, size]
    lib.meshopt_simplifyScale.restype = scalar
    lib.meshopt_simplify.argtypes = [ptr, ptr, size, ptr, size, size, size, scalar, ct.c_uint, ptr]
    lib.meshopt_simplify.restype = size
    while header := sys.stdin.buffer.read(12):
        nv, ni, limit = struct.unpack('<IIf', header)
        positions = (scalar * (3 * nv))(*struct.unpack(f'<{3*nv}H', sys.stdin.buffer.read(6*nv)))
        indices = (ct.c_uint * ni)(*struct.unpack(f'<{ni}I', sys.stdin.buffer.read(4*ni)))
        if max(indices) >= nv or ni % 3:
            raise ValueError('invalid input mesh')
        result = (ct.c_uint * ni)()
        scale = lib.meshopt_simplifyScale(positions, nv, 12)
        # Keep borders locked and aim for a quarter of the input triangles.
        count = lib.meshopt_simplify(result, indices, ni, positions, nv, 12,
                                     3 * (ni // 12), limit / scale, 1, None)
        sys.stdout.buffer.write(struct.pack(f'<I{count}I', count, *result[:count]))
        sys.stdout.buffer.flush()


if __name__ == '__main__':
    main()
