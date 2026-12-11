# Stage-zero PE32+ wrapper for the flat, position-independent kernel fixture.
.text
.globl efi_main
efi_main:
    subq $40, %rsp
    call kernel
    addq $40, %rsp
    xorq %rax, %rax
    ret

.p2align 4
kernel:
    .incbin "kernel.bin"

# Keep a base relocation so OVMF can load the EFI application at any address.
.data
.quad efi_main
