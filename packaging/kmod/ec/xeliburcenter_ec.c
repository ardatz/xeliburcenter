// SPDX-License-Identifier: GPL-3.0-or-later
/*
 * Xeliburcenter EC erişimi: /dev/xeliburcenter_ec (yalnız root).
 *
 * Bazı dağıtımlar ec_sys modülünü derlemiyor (ör. Fedora); Secure Boot kilidi de debugfs'e yazmayı engelliyor.
 * Bu modül çekirdeğin kendi ec_read/ec_write işlevlerini kullanır. Okuma serbest; yazma yalnız iki fan hedef
 * kaydına (0x2C, 0x2D) ve yalnız 0–100 ya da 0xFF (otomatik) değerine açıktır.
 */
#include <linux/acpi.h>
#include <linux/fs.h>
#include <linux/miscdevice.h>
#include <linux/module.h>
#include <linux/uaccess.h>

#define EC_SIZE 256
#define CPU_FAN_TARGET 0x2C
#define GPU_FAN_TARGET 0x2D

static ssize_t xec_read(struct file *f, char __user *buf, size_t count, loff_t *off)
{
	size_t done = 0;

	while (done < count && *off >= 0 && *off < EC_SIZE) {
		u8 v;
		int err = ec_read(*off, &v);

		if (err)
			return done ? done : err;
		if (put_user(v, buf + done))
			return -EFAULT;
		done++;
		(*off)++;
	}
	return done;
}

static ssize_t xec_write(struct file *f, const char __user *buf, size_t count, loff_t *off)
{
	u8 v;
	int err;

	/* Tek seferde tek bayt: her yazma ayrı denetlenir. */
	if (count != 1)
		return -EINVAL;
	if (*off != CPU_FAN_TARGET && *off != GPU_FAN_TARGET)
		return -EPERM;
	if (get_user(v, buf))
		return -EFAULT;
	if (v > 100 && v != 0xFF)
		return -EINVAL;
	err = ec_write(*off, v);
	if (err)
		return err;
	(*off)++;
	return 1;
}

static const struct file_operations xec_fops = {
	.owner = THIS_MODULE,
	.read = xec_read,
	.write = xec_write,
	.llseek = default_llseek,
};

static struct miscdevice xec_dev = {
	.minor = MISC_DYNAMIC_MINOR,
	.name = "xeliburcenter_ec",
	.fops = &xec_fops,
	.mode = 0600,
};

static int __init xec_init(void)
{
	u8 v;

	/* EC yoksa aygıt da açılmasın. */
	if (ec_read(0, &v) == -ENODEV)
		return -ENODEV;
	return misc_register(&xec_dev);
}

static void __exit xec_exit(void)
{
	misc_deregister(&xec_dev);
}

module_init(xec_init);
module_exit(xec_exit);
MODULE_DESCRIPTION("Xeliburcenter EC fan access");
MODULE_LICENSE("GPL");
