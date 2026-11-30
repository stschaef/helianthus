#include <stdio.h>
#include <ctype.h>

/* Echo stdin upper-cased, then count lines. */
int main(void) {
  char buf[256];
  int lines = 0;
  while (fgets(buf, sizeof buf, stdin)) {
    for (char *p = buf; *p; p++) *p = (char)toupper((unsigned char)*p);
    fputs(buf, stdout);
    lines++;
  }
  printf("%d lines\n", lines);
  return 0;
}
