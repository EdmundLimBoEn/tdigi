! SPDX-License-Identifier: GPL-3.0-or-later
! Independent bottom-up merge sort written for TDIGI; no Numerical Recipes code.
! Produce an ascending 1-based permutation without changing the input.
! Equal values retain their input order.
subroutine indexx(arr,n,indx)
  implicit none
  integer, intent(in) :: n
  real, intent(in) :: arr(n)
  integer, intent(out) :: indx(n)
  integer :: scratch(n), width, start, mid, last, left, right, dest, k
  do k=1,n
     indx(k)=k
  enddo
  width=1
  do while(width<n)
     do start=1,n,2*width
        mid=min(start+width-1,n)
        last=min(start+2*width-1,n)
        left=start
        right=mid+1
        do dest=start,last
           if(left>mid) then
              scratch(dest)=indx(right)
              right=right+1
           else if(right>last) then
              scratch(dest)=indx(left)
              left=left+1
           else if(arr(indx(right))<arr(indx(left))) then
              scratch(dest)=indx(right)
              right=right+1
           else
              scratch(dest)=indx(left)
              left=left+1
           endif
        enddo
     enddo
     indx=scratch
     if(width>n/2) exit
     width=2*width
  enddo
end subroutine indexx

! Preserve the existing value-sort ABI using the same independently authored
! permutation routine. The temporary copy avoids aliasing a changing array.
subroutine shell(n,a)
  implicit none
  integer, intent(in) :: n
  real, intent(inout) :: a(n)
  integer :: order(n)
  real :: sorted(n)
  call indexx(a,n,order)
  sorted=a(order)
  a=sorted
end subroutine shell
