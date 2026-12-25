#!/usr/bin/env python3
"""Sample large flat color regions in a targeted screenshot of the fixture-only native window.
This is a palette regression, not a pixel-equivalence or UX test. Requires Pillow.
"""
import argparse
import json
from collections import Counter
from pathlib import Path
from PIL import Image


# Fractions in the app-client crop, not the user's desktop. With Explorer
# visible, bottom panel closed and no overlay, the two broad regions should
# be dominated by their surface colors even with text/gutter/tree items.
REGIONS = [
    ("editor", (0.59, 0.36, 0.76, 0.73), (18,19,20)),
    ("explorer", (0.09, 0.53, 0.17, 0.80), (25,26,27)),
]

def connected_band(img,logical_width,logical_height):
    """Measure the visible, unoccupied stretch of the default Connected tab strip.
    Requires one short-name open tab; a long set of tabs may cover the strip.
    Deliberately separate from overall fidelity. Coordinates are app-client.
    """
    width,height=img.size
    scale=height/logical_height
    left=int(width*.77); right=int(width*.86)
    stop=min(round(scale*120),height)
    def within(color,target):
        return max(abs(a-b) for a,b in zip(color,target))<=1
    # Use a majority vote to ignore sparse icons, text and subpixel edges.
    table=[sum(within(img.getpixel((x,y)),(32,33,34)) for x in range(left,right)) >= (right-left)*.7
           for y in range(stop)]
    starts=[y for y,yes in enumerate(table) if yes and (y==0 or not table[y-1])]
    ends=[y+1 for y,yes in enumerate(table) if yes and (y+1==len(table) or not table[y+1])]
    runs=sorted(zip(starts,ends),key=lambda t:t[1]-t[0],reverse=True)
    if not runs: return {"status":"missing", "expected_rgb":[32,33,34]}
    a,b=runs[0]
    top=a/scale
    thickness=(b-a)/scale
    return {"status":"pass" if 32<=top<=43 and 26<=thickness<=31 else "mismatch",
            "expected_rgb":[32,33,34],"logical_top":round(top,2),
            "logical_thickness":round(thickness,2),"expected_header_height":29,
            "source":"Dark 2026 editorGroupHeader.connectedTabsBackground, Modern UI connected normal tab row"}

def analyze(img, logical_width, logical_height, tolerance=2):
    img=img.convert("RGB")
    width,height=img.size
    if abs(width/logical_width-height/logical_height)>0.025:
        raise ValueError(f"expected client crop with logical aspect {logical_width}:{logical_height}; got {width}:{height}")
    rows=[]
    for region,(x0,y0,x1,y1),target in REGIONS:
        box=(round(width*x0),round(height*y0),round(width*x1),round(height*y1))
        crop=img.crop(box)
        counts=Counter(crop.get_flattened_data() if hasattr(crop, "get_flattened_data") else crop.getdata())
        matches=sum(count for color,count in counts.items() if max(abs(c-t) for c,t in zip(color,target))<=tolerance)
        share=matches/(crop.width*crop.height)
        rows.append({"region":region,"pixel_bounds":box,"expected_rgb":target,"dominant_rgb":counts.most_common(1)[0][0],
                     "fraction_matching":round(share,4),"status":"pass" if share>=0.50 else "mismatch"})
    return {"kind":"source-derived surface-color gate only","source":"microsoft/vscode@37fc5ba5256:extensions/theme-defaults/themes/2026-dark.json",
            "target":"Dark 2026, Modern UI default density, unoccluded central text editor + expanded side bar, bottom panel closed",
            "physical_pixels":img.size,"logical_window":[logical_width,logical_height],"rgb_tolerance":tolerance,"regions":rows}

if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("image",type=Path,help="App-produced synthetic client-only PNG; no screenshots of a desktop.")
    ap.add_argument("--width",type=int,default=1080);ap.add_argument("--height",type=int,default=710)
    ap.add_argument("--connected-tab",action="store_true",help="Additionally check connected tab-strip color and geometry; open just one short-name editor tab.")
    a=ap.parse_args()
    if a.width<=0 or a.height<=0:ap.error("invalid logical window size")
    with Image.open(a.image) as img:
        result=analyze(img,a.width,a.height)
        if a.connected_tab:
            result["connected_band"]=connected_band(img.convert("RGB"),a.width,a.height)
    print(json.dumps(result,indent=2))
    raise SystemExit(0 if all(r['status']=='pass' for r in result['regions']) and result.get('connected_band',{'status':'pass'})['status']=='pass' else 1)
