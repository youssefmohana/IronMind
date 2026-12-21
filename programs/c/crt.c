/* A C program as MSVC builds them, for the tests: the C runtime's start-up,
   printf, memory, strings, files and exit codes. Built twice by build.cmd:
   with the C runtime in DLLs (/MD) and inside the program (/MT). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int compare(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

static int exits = 0;
static void at_exit(void) {
    exits++;
    printf("atexit ran %d time\n", exits);
}

int main(int argc, char **argv) {
    int numbers[] = {5, 3, 9, 1, 7};
    char line[64];
    char *copy;
    FILE *f;

    printf("hello from C: %d argument(s), first %s\n", argc, argv[0]);
    printf("numbers %d %i %u %x %X %05d %-4d| %ld %lld %zu %c %s %%\n", -42, 7, 3000000000u, 255, 255, 42, 7, -1L, 1LL << 40, sizeof(int), 'A', "text");
    printf("floats %.2f %8.3f %e %g\n", 3.14159, -2.5, 12345.678, 0.0001);

    copy = malloc(32);
    strcpy(copy, "memory");
    copy = realloc(copy, 4096);
    strcat(copy, " grows");
    printf("%s, %d bytes long, compares %d\n", copy, (int)strlen(copy), strcmp(copy, "memory grows"));
    free(copy);
    copy = calloc(16, 4);
    printf("calloc gives zeros: %d\n", copy[0] + copy[63]);
    free(copy);

    qsort(numbers, 5, sizeof(int), compare);
    snprintf(line, sizeof line, "sorted %d %d %d %d %d", numbers[0], numbers[1], numbers[2], numbers[3], numbers[4]);
    puts(line);

    f = fopen("/crt.txt", "w");
    if (!f) {
        puts("fopen for writing failed");
        return 3;
    }
    fprintf(f, "written by the C runtime %d\n", 42);
    fclose(f);
    f = fopen("/crt.txt", "r");
    if (!f || !fgets(line, sizeof line, f)) {
        puts("reading back failed");
        return 4;
    }
    fclose(f);
    printf("read back: %s", line);

    atexit(at_exit);
    return 7;
}
