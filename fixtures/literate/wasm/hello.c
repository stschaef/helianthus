#include <stdio.h>

int main(int argc, char **argv) {
  printf("hello from C via WASI (argc=%d)\n", argc);
  fprintf(stderr, "a line on stderr\n");
  return 3;
}
