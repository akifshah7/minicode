/* Areas of shapes, to show minicode's indenting in a C file with tabs. */

#include <stdio.h>
#include <string.h>

static double area(const char *shape, double size)
{
	if (strcmp(shape, "square") == 0)
		return size * size;

	return 0;
}

int main(void)
{
	const char *shapes[] = { square, circle, star };
	int i;

	for (i = 0; i < 3; i++)
	printf("%s %.1f\n", shapes[i],
	       area(shapes[i], i + 1));
		return 0;
}
