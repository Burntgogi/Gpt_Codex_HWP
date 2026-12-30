"""Offline disk and RSS check. Run from the package folder after building.
Uses a real section, not trailing padding. Requires Python 3, psutil and Pillow.
"""
import base64
import sys
import json
import random
import hashlib
import io
from PIL import Image
from pathlib import Path
import subprocess
import tempfile
import time
import zipfile

import psutil

MIB = 2**20
HERE = Path(__file__).resolve().parent.parent
ROW = ('<hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>'
       + '신문 장문 자료 가나다라마 1234567890 ' * 24 + '</hp:t></hp:run></hp:p>\n').encode()


def build(folder, size, seed, *, row=ROW, count=None, compress=False, label="긴문서"):
    dest = folder / f"{label}-{size}.hwpx"
    n = count or size * MIB // len(row) + 1
    codec = zipfile.ZIP_DEFLATED if compress else zipfile.ZIP_STORED
    with zipfile.ZipFile(seed) as source, zipfile.ZipFile(dest, "x", compression=codec,
            compresslevel=1 if compress else None) as target:
        for name in source.namelist():
            data = source.read(name)
            if name != "Contents/section0.xml":
                target.writestr(name, data, compress_type=zipfile.ZIP_STORED)
                continue
            start, end = data.split(b"</hs:sec>")
            with target.open(name, "w") as xml:
                xml.write(start)
                chunk = row * 1024
                for _ in range(n // 1024):
                    xml.write(chunk)
                xml.write(row * (n % 1024))
                xml.write(ROW.replace("신문 장문 자료 가나다라마 1234567890 ".encode() * 24,
                                      "마지막 확인 항목".encode()))
                xml.write(b"</hs:sec>" + end)
    return dest, n
