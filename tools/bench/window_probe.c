/* macOS window presence probe. Reads only layer, owner PID and bounds, plus a boolean synthetic-filename title match on selected PIDs only; no
 * screen captures, names returned, accessibility permissions or focus changes.
 * Pass PID numbers on stdin; output 1 if one owns an on-screen normal window.
 */
#include <CoreGraphics/CoreGraphics.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(void) {
    char line[32768];
    puts("ready"); fflush(stdout);
    while (fgets(line, sizeof(line), stdin)) {
        int pids[1024], n=0, found=0;
        char *ctx=NULL;
        for (char *p=strtok_r(line," ,\n",&ctx); p && n<1024; p=strtok_r(NULL," ,\n",&ctx))
            if(atoi(p)>0) pids[n++]=atoi(p);
        CFArrayRef a=CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,kCGNullWindowID);
        if (!a) { puts("-1"); fflush(stdout); continue; }
        for (CFIndex i=0; i<CFArrayGetCount(a)&&found!=2; ++i) {
            CFDictionaryRef d=(CFDictionaryRef)CFArrayGetValueAtIndex(a,i);
            CFNumberRef np=CFDictionaryGetValue(d,kCGWindowOwnerPID), nl=CFDictionaryGetValue(d,kCGWindowLayer);
            CFDictionaryRef b=CFDictionaryGetValue(d,kCGWindowBounds);
            int owner=0,layer=-1; CGRect rect;
            if (!np||!nl||!b||!CFNumberGetValue(np,kCFNumberIntType,&owner)||!CFNumberGetValue(nl,kCFNumberIntType,&layer)||layer!=0||
                !CGRectMakeWithDictionaryRepresentation(b,&rect)||rect.size.width<300||rect.size.height<160) continue;
            for(int j=0;j<n;++j) if(pids[j]==owner){
                if(!found) found=1;
                CFStringRef title=CFDictionaryGetValue(d,kCGWindowName);
                if(title && CFGetTypeID(title)==CFStringGetTypeID() &&
                   CFStringFind(title,CFSTR("start.txt"),0).location!=kCFNotFound) found=2;
                break;
            }
        }
        CFRelease(a);
        puts(found==2?"2":found?"1":"0"); fflush(stdout);
    }
    return 0;
}
