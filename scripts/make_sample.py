"""Creates a sample Traktor collection with real (silent) MP3 files for testing Meta.

Usage: python scripts/make_sample.py <output-folder>
Requires ffmpeg on PATH.
"""
import os, subprocess, sys, html

out = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "sample")
music = os.path.join(out, "Music")
os.makedirs(music, exist_ok=True)

tracks = [
    ("Daft Punk", "One More Time", "Discovery", "House", 123),
    ("Bicep", "Glue", "Bicep", "Electronic", 130),
    ("Fred again..", "Delilah (pull me out of this)", "Actual Life 3", "House", 130),
    ("Peggy Gou", "(It Goes Like) Nanana", "I Hear You", "House", 125),
    ("Disclosure", "Latch", "Settle", "UK Garage", 122),
    ("Röyksopp", "Eple", "Melody A.M.", "Downtempo", 112),
    ("Caribou", "Can't Do Without You", "Our Love", "Electronic", 124),
    ("Bonobo", "Kerala", "Migration", "Downtempo", 122),
    ("Four Tet", "Baby", "Sixteen Oceans", "Electronic", 124),
    ("Moderat", "A New Error", "Moderat", "Techno", 128),
    ("Jamie xx", "Gosh", "In Colour", "Electronic", 124),
    ("Kerri Chandler", "Rain", "Rain EP", "Deep House", 122),
]

def esc(s):
    return html.escape(s, quote=True).replace("&#x27;", "&apos;")

def dir_key(path):
    # "C:\a\b\" -> volume "C:", dir "/:a/:b/:"
    drive, rest = os.path.splitdrive(path)
    parts = [p for p in rest.replace("\\", "/").split("/") if p]
    return drive, "/:" + "".join(p + "/:" for p in parts)

vol, d = dir_key(music)
entries, keys = [], []
for i, (artist, title, album, genre, bpm) in enumerate(tracks):
    fname = f"{i+1:02d} {artist} - {title}.mp3".replace("/", "-").replace(":", "")
    fpath = os.path.join(music, fname)
    if not os.path.exists(fpath):
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo",
                        "-t", "8", "-b:a", "128k", "-metadata", f"artist={artist}", "-metadata", f"title={title}", fpath], check=True)
    key = vol + d + fname
    keys.append(key)
    entries.append(
        f'<ENTRY MODIFIED_DATE="2025/6/1" MODIFIED_TIME="3600" AUDIO_ID="AAA" TITLE="{esc(title)}" ARTIST="{esc(artist)}">'
        f'<LOCATION DIR="{esc(d)}" FILE="{esc(fname)}" VOLUME="{vol}" VOLUMEID="{vol}"></LOCATION>\n'
        f'<ALBUM TRACK="{i+1}" TITLE="{esc(album)}"></ALBUM>\n'
        f'<MODIFICATION_INFO AUTHOR_TYPE="user"></MODIFICATION_INFO>\n'
        f'<INFO BITRATE="128000" GENRE="{esc(genre)}" KEY="{["8A","9A","10B","4A"][i%4]}" PLAYTIME="{180+i*13}" PLAYTIME_FLOAT="{180+i*13}.0" IMPORT_DATE="2025/6/1" RELEASE_DATE="20{10+i}/1/1" FLAGS="12" FILESIZE="128" RANKING="{(i%6)*51}"></INFO>\n'
        f'<TEMPO BPM="{bpm}.000000" BPM_QUALITY="100.000000"></TEMPO>\n'
        f'<LOUDNESS PEAK_DB="-0.5" PERCEIVED_DB="0.0" ANALYZED_DB="0.0"></LOUDNESS>\n'
        f'<MUSICAL_KEY VALUE="{i%24}"></MUSICAL_KEY>\n'
        f'</ENTRY>\n')

def pl(name, idx, uuid):
    items = "".join(f'<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="{esc(keys[j] if j >= 0 else vol + d + "deleted track.mp3")}"></PRIMARYKEY></ENTRY>\n' for j in idx)
    return f'<NODE TYPE="PLAYLIST" NAME="{esc(name)}"><PLAYLIST ENTRIES="{len(idx)}" TYPE="LIST" UUID="{uuid}">{items}</PLAYLIST>\n</NODE>\n'

playlists = (
    '<NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="5">'
    + pl("Preparation", [], "p0")
    + pl("Warm-up", [5, 7, 8, 0, 6], "p1")
    + '<NODE TYPE="FOLDER" NAME="Gigs"><SUBNODES COUNT="2">'
    + pl("Friday @ Club", [1, 2, 3, 4, 9, 10, 11, -1], "p2")
    + '<NODE TYPE="FOLDER" NAME="2026"><SUBNODES COUNT="1">' + pl("New Year's Eve", list(range(12)), "p3") + '</SUBNODES>\n</NODE>\n'
    + '</SUBNODES>\n</NODE>\n'
    + '<NODE TYPE="SMARTLIST" NAME="House &amp; Garage"><SMARTLIST UUID="s1"><SEARCH_EXPRESSION VERSION="1" QUERY="$GENRE % &quot;House&quot;"></SEARCH_EXPRESSION></SMARTLIST>\n</NODE>\n'
    + pl("Chill", [5, 7], "p4")
    + '</SUBNODES>\n</NODE>\n'
)

nml = ('<?xml version="1.0" encoding="UTF-8" standalone="no" ?>\n'
       '<NML VERSION="19"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor"></HEAD>\n'
       '<MUSICFOLDERS></MUSICFOLDERS>\n'
       f'<COLLECTION ENTRIES="{len(entries)}">' + "".join(entries) + '</COLLECTION>\n'
       '<SETS ENTRIES="0"></SETS>\n'
       '<PLAYLISTS>' + playlists + '</PLAYLISTS>\n'
       '<INDEXING></INDEXING>\n'
       '</NML>\n')
with open(os.path.join(out, "collection.nml"), "w", encoding="utf-8", newline="") as f:
    f.write(nml)
print(os.path.join(out, "collection.nml"))
